# Halo CE (MCC build): round 3, the carry-over items

Closes what `1-ce-level.md` (R1) and `2-ce-placed.md` (R2) left open about how the MCC build draws a level: the fog screen, fog on everything that is not opaque structure, water, glass, `shader_transparent_generic`, weather, the specular-lightmap and reflection passes, placed decals from loose tags, and four small items. Sections A–F below hold the detail; this front part is the index, the short answers and what is still open.

## 0. Method, sources, conventions

| Tag | Meaning |
|---|---|
| `[read]` | Decompiled or disassembled this round. Function name and address follow. `MCC` = `haloce_mcc_tag_test.exe` (the target), `HCEX` = `HCEX_Release.xex` (Xbox 360; Bungie names and struct types), `TOOL` = `haloce_mcc_tool.exe`, `SAP` = `haloce_mcc_sapien.exe`. |
| `[tag]` | Seen in a kit tag under `~/Halo/haloce_mcc/tags`; tag and field named. |
| `[src]` | Read in the kit shader source under `~/Halo/haloce_mcc/shaders`. |
| `[inferred]` | Not read directly; reasoning given. |

- Where the two game builds differ, MCC is stated and the difference flagged. "MCC" always means the tag build that was read; the shipped game DLL was not opened.
- Tag offsets are decimal byte offsets into the tag struct (`definitions/haloce_mcc/<group>.json`). Render-state numbers are D3D9 ids as in R1 §0. Depth is reversed in MCC (clear 0, test GREATEREQUAL).
- The round was run as five parallel researchers (sections A–E), each with its own scratch directory under `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/`, plus the coordinator (section F: the runtime-decal builder, small closures, and cross-checks of the claims that change the plan most). Each section ends with its own closed list, open list and table of functions named.
- **162 more MCC functions were named and saved** (A 30, B 34, C 14, D 35, E 41, F 8): 409 with the earlier rounds. Names are HCEX's where the function matches by structure, constants and asserts; descriptive ones are marked in each table.
- **The MCC database does not define every piece of code as a function.** Several tag postprocess procs are loose code: `scenario_structure_bsp` 0x8906F0, `gbxmodel` 0x7D9E60, `point_physics` 0x825DF0, the `light` block proc 0x7F83C0, `wind_update` 0x873E30. They were read as disassembly and left undefined. A scan "over all functions" does not see them; that is how round 2 missed the decal rebuild (F.1).
- Databases: MCC tag_test and HCEX throughout; then tool and Sapien one at a time for F.1. All four are closed; tag_test was saved with the new names.

### Where each item is

| Item | Section |
|---|---|
| 1 Fog screen | A.1 |
| 2 Fog on transparent shaders, objects, effects, decals, sky | A.2 (generic's vertex side also C.1.5; water and glass fog state B.2.6, B.3.7) |
| 3 Water on structure | B.1, B.2 |
| 4 Glass on structure | B.1, B.3 |
| 5 `shader_transparent_generic` | C.1 |
| 6 Weather and wind | D.1 |
| 7 Specular lightmap, reflection passes | C.2 |
| 8 Placed decals: who builds them | F.1 |
| 8 Placed decals: geometry | E |
| 9a Difficulty bits · 9b Euler angles · 9c gbxmodel at load · 9d mirrors | D.2 · D.3 · D.4 · D.5 |
| 10 Other closures | F.2, F.3, and each section's closed list |

## 1. The short answers

| Item | Answer | Where |
|---|---|---|
| 1 | The fog screen runs on the primary scene target when the eye density is above 0 (camera below `start distance from fog plane`, or the sky's indoor fog screen). Up to 4 full-screen quads, one per layer, textured with consecutive bitmaps of `map`, rotated by camera yaw × `rotation multiplier`, scrolled by strafing and by a wind state, recycled front to back as the camera moves. With a density gradient (all 11 kit tags) sub-pass 0 changes no colour: it redraws opaque structure and up to 128 opaque model groups to put a depth ramp in destination alpha; sub-pass 1 adds `colour × (1 − Π(1 − τᵢ)) × ramp`. **Additive.** A one-pass version from the depth buffer is given | A.1.9, A.1.10 |
| 2 | Only `_rasterizer_window_set_fog` writes c6–c9; R1's table stands. Every vertex shader with fog computes the same term `F = (1 − Af)(1 − Pf)`. There is no fog colour and no fixed-function fog: `FOGENABLE` is a dead state. Transparent shaders fade by `F` toward their blend function's neutral value. Objects take atmospheric fog **once per object** from pixel constants computed on the CPU, and planar fog per vertex through `model_fogged`. Water uses the atmospheric term only, and only with its flag bit 2. Opaque sky parts get no fog. A table gives what to load in each case; the previewer's zeros are exactly the engine's no-fog state | A.2.2–A.2.9 |
| 3 | Water is up to three passes on the non-`_m` shaders: (1, flag bit 0) a reflection brightness into destination alpha; (2, flag bit 1) the base map multiplies the background; (3, always) the reflection is added, with DESTALPHA (flag bit 0) or ONE as source factor. The ripples are a 128×128 bump target with 4 mips, **rebuilt once per frame from the first water shader drawn**, blended from the ripple maps (the kit HLSL's `lerp` order swaps the ripple weights; MCC does what the source says). Tint is one constant per group from the material plane and the camera forward. Neither the lightmap nor the lighting block enters. Slot: pass 18, unsorted among water; `draw before fog` water draws colour at pass 14 and depth only at pass 18 | B.2 |
| 4 | Glass: tint multiplies the background, reflection adds (one pass in both builds; there is no two-pass form), diffuse alpha-blends on top. Diffuse adds the lightmap to the material lighting block (declaration 2, texture 2). Reflection type 2 samples the mirror target, and such glass draws **nothing at all** when no mirror view was rendered. The specular map fields are not read. Decal-flagged glass (119 kit materials) draws at submission | B.3 |
| 5 | Generic is drawn by `rasterizer_dx9_transparent_generic_draw` for structure and objects alike. The pixel shader is `fx/transparent_generic_shader.psh` compiled per shader with `FIRST_MAP_IS_CUBE` and one `S<n>_CONFIGURATION` macro per stage, cached by a 232-byte key; the engine appends a final fade/fog stage. Vertex shader by first map type and flags; blend by `framebuffer blend function`. `alpha-tested` does nothing. 778 of the 3,040 structure materials are decal-flagged and draw at submission (pass 14), unsorted | C.1 |
| 6 | Weather is a box of particles that wraps around the camera (27 boxes drawn), `N = density × w³` per type from a pool of 512, placed uniformly at random, so a still needs no simulation. Motion, wind (`wind` tag and palette direction/magnitude), depth and height fades and polyhedra exclusion are transcribed. The sprites queue into the transparent sort and draw at pass 21, not 17. No weather in a mirrored view | D.1 |
| 7 | Specular lightmap constants: c0 brightness, c1 perpendicular colour, c2 parallel colour, c3 multiplier. **MCC zeroes the block before uploading it, so the pass contributes nothing** (checked twice, F.4). Reflection: type 2 uses effect 32 (bumped), not 35; formulas, cube selection and the lightmap mask are given, with a one-pass equivalent | C.2 |
| 8 | **The game rebuilds `runtime decals` and the cluster ranges from the scenario's `decals` at every sbsp load**; the loose block is discarded and is stale anyway (218 of its 4,376 entries match no current scenario decal; 979 that the rule yields are missing). Rule: `p = position − 0.1 × direction(yaw, pitch)`, keep if `p` is in a leaf of this BSP, sort by cluster. Tool runs the same code; Sapien has none of it. The geometry (seeded generator, exact order of random calls, projection, surface flood, 2D clip, wrap pass, uv, colour, draw) is transcribed; 94% of placed kit decals are wrap types, so the flood and wrap cannot be dropped | F.1, E |
| 9a | The difficulty bits have no reader in either build. Show every placement with bit 0 clear | D.2 |
| 9b | Radians; [0] yaw, [1] pitch, [2] roll. Columns (forward, left, up) = `Rx(roll) · Ry(−pitch) · Rz(yaw)`; formulas given. Two independent reads agree | D.3 |
| 9c | The five cutoffs are reversed in place at load, as R2 inferred. The same postprocess builds the model's `markers` block from the permutations' markers (empty in 468 of 469 kit models), fills default uv scales and the per-node inverse matrices | D.4 |
| 9d | Mirrors are drawn by default: one mirror plane per frame, the whole scene rendered first into target 2 from the mirrored camera, then sampled by `dynamic mirror` environment surfaces and type 2 glass. Needs a single window | D.5 |

## 2. Corrections to rounds 1 and 2

| Earlier text | Correction | Where |
|---|---|---|
| R2 §5.1: the game never reads scenario `decals`; nothing rebuilds the cluster ranges; "build from the scenario decals or from all runtime decals" | The sbsp postprocess reads them and rebuilds at load. Build from scenario decals only | F.1 |
| R1 §11: runtime decals "already baked into the loose sbsp" | Baked, but ignored by the game | F.1 |
| R1 §2.7: specular lightmap adds `brightness × …` | Inert in MCC | C.2.2 |
| R1 §2.7: reflection type 2 → effect 35 | Effect 32 | C.2.5 |
| R1 §1.2 pass 17: weather and particles draw there | Sprites and contrails queue as transparent groups and draw in the sorted pass 21 (two other callers of the queue were not opened) | B.4, D |
| R1 §8.1: decal-flagged shaders "get geometry flags 7" | They draw at submission (pass 14), unsorted, with a depth bias | B.1.2, C.1.3 |
| R1 §8.1/§5: material flag `fog plane` | Reaches nothing; the offset is always zero | A.2.7, B |
| R1 §9.4: fog region decides the weather palette | A region with palette −1 falls back to the cluster | D |
| R1: `rasterizer_set_texture` = MCC 0x840EF0 | That is HCEX's `rasterizer_set_texture_for_effect`; HCEX's `rasterizer_set_texture` is MCC 0x840AC0 | C |
| R2 §5.2: editor sequence counter, snap to axis, "1024 vertices" | Neither editor branch runs in the game; the sprite is sprite 0 of a random sequence; 1,024 internal vertices and 12 per polygon | E |
| R2 §5.3: `decal.vsh` zeroes `D1` when fogged | `D1` is not read by the MCC pixel shader | A.2.3 |
| R2 §9: cutoff reversal `[inferred]` | `[read]` | D.4 |
| Stored `maximum sprite extent` in `decal` tags | Recomputed at load; the stored 16.0 is wrong for all 37 sprite decals | E.3 |

## 3. Status of the earlier open-question lists

| R1 §13 | Status | | R2 §13 | Status |
|---|---|---|---|---|
| 1 fog screen | closed, A.1 | | 1 difficulty bits | closed, D.2 |
| 2 fog in other shaders | closed, A.2 | | 2 bit 4, appearance index | closed, D.2 |
| 3 water | closed, B.2 | | 3 placed decals in the tag build | closed, F.1 |
| 4 glass in MCC | closed, B.3 | | 4 Euler convention | closed, D.3 |
| 5 specular lightmap constants | closed, C.2.2 | | 5 cutoff reversal | closed, D.4 |
| 6 detail objects | closed in R2 | | 6 light fixture datum readers | open |
| 7 decals | closed, R2 + E + F.1 | | 7 decal arithmetic | closed, E |
| 8 weather | closed, D.1 | | 8 lens flare reflections, occlusion history | open (not wanted this round) |
| 9 lens flare draw | open (as R2 #8) | | 9 dead-unit pose | open |
| 10 lighting consumers | closed in R2 | | 10 light tag run-time pad | closed, F.2 |
| 11 `true atmospheric fog` | closed, A.2.7 | | 11 MCC map ids in the fix-ups | open |
| 12 opaque sky parts | closed, A.2.7 | | 12 scavenger hunt, terminals, skulls | open |
| 13 extra `render_window` argument | closed, A | | 13 netgame flag consumers | open |
| 14 `set_effect_ambient` | closed, F.3 | | 14 object flags 0x2000, 0x20000 | open |
| 15 fake-light constants | closed, C.2.8 | | 15 dynamic-light specular pass, gel constants | open |
| 16 particles and the transparent sort | mostly closed, B.4, D | | 16 Sapien's drawing of placements | open; Sapien has no decal rebuild (F.1.1) |
| 17 `transition structure bsp` | open | | 17 MCC-only calls in the placement walk | closed, D.2 |
| 18 HCEX lightmap pass compared | closed, C.2.8 | | 18 render-state pool | open |

## 4. What remains open

Each section's own list says what was tried. Collected, by how much it can change a picture:

| Open | Why it matters | Section |
|---|---|---|
| Nothing here was compared with a running game. The decal build in particular is a transcription checked only for self-consistency on 549 decals | Parity | E, all |
| Dead-unit pose (which animation the placement ping selects) | 330 of the kit's 542 biped placements carry `dead` | R2 #9 |
| Whether the shipped MCC game also zeroes the specular-lightmap constants; HCEX's pixel shader for that pass | Only the tag build was read | C.2.2 |
| Water: is the swapped ripple-weight order a slip in the shader port; decode of p8 ripple maps | MCC's behaviour is not in doubt, only its origin | B.5 |
| Mirror image orientation in target 2 (stored flipped or not) | Mirror lookup; three sections touch it, none read the target-2 blit | B.5, C, D.5 |
| Depth-bias values on their way to D3D11 (sign under reversed depth, unit) | Decals and decal-flagged transparents | B.5, C, E |
| Fog inside the particle and contrail draw code; a8y8 channel layout (luminance in `.b`) | Read from shader source only | A |
| Fog screen with equal near and far density (drawn twice) | No kit tag reaches it | A.1.10 |
| Generic: periodic-function table contents; who passes "skip defaults" to `shader_postprocess`; geometry flag bits 0 and 2 | Animation curves are tables, not formulas | C |
| Weather: `seed_random_direction3d`, `rgb_colors_interpolate`; zsprite and multitexture effect constants | Bit-exact particles only | D |
| gbxmodel `blend shared normals` at load (4 kit models); marker sort comparators | Normals on four models | D.4 |
| Order of placed decals inside one cluster (CRT `qsort`); BSP ray ties | Overlapping decals of one layer | F.1.6, E |
| sbsp postprocess callees 0x4C6F60 and 0x88E240; who calls postprocess procs with the skip argument | Not drawing | F.1.2 |
| Lens flare reflections and occlusion history; `transition structure bsp`; light fixture datum readers; map-id fix-ups; scavenger hunt objects; netgame flags; object flags; dynamic-light specular and gel constants; Sapien's own drawing; render-state pool | Carried over untouched | R1 #9, #17; R2 #6, #8, #11–#16, #18 |

---

# A. Fog screen; planar and atmospheric fog on everything that is not opaque structure

Round 3, researcher A. Target: `haloce_mcc_tag_test.exe` (`MCC`); names and types from `HCEX_Release.xex` (`HCEX`). Tags as in R1 §0: `[read]`, `[tag]`, `[src]`, `[inferred]`. Decompiles and disassembly used here are in `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/A/` (`mcc_<addr>_<name>.c`, `asm_<addr>_<name>.txt`).

Corrections and additions to what this round was handed, all `[read]`:

- The fog screen does **not** need "one window". The test is `global_window_parameters.render_target == 1` (the word at MCC 0x5632298; 1 = primary scene target, 2 = mirror target) and `window_index <= 3` (word at 0x563229A). `global_window_parameters` is 600 bytes at 0x5632298: +0 render target, +2 window index, +4 mirror-rendered flag, +5 "not the first window", +6 camera-outside-BSP flag, +8 `render_camera` (84 bytes, 0x56322A0), +92 `render_frustum` (0x56322F4; `world_to_view` at 0x5632304), +488 `render_fog` (0x5632480). MCC `_rasterizer_window_begin` 0x83F2A0, `render_window` 0x827110.
- With the depth gradient on (every kit tag), sub-pass 0 of the fog screen changes **no colour** in MCC; the picture is made by sub-pass 1 alone, and it is additive (A.1.9, A.1.10).
- `render_model`'s geometry flag 0x40 and the per-object atmospheric amount were not in the brief: objects take atmospheric fog **once per object on the CPU**, not per vertex (A.2.5).

---

## A.1 Fog screen

### A.1.1 Source data

`fog` tag, screen-layer block at tag offset 132 (HCEX type `fog_screen`, 112 bytes). Offsets: tag / block. `[tag]` + HCEX type.

| Tag | Block | Field | Use |
|---|---|---|---|
| 132 | 0 | `flags` word: bit 0 `no environment multipass`, bit 1 `no model multipass`, bit 2 `no texture-based falloff` | A.1.9 |
| 134 | 2 | `layer count` short | 0 = off; postprocess clamps to [0, 4] |
| 136, 140 | 4, 8 | `distance gradient` = `near_distance`, `far_distance` | layer depths, depth gradient |
| 144, 148 | 12, 16 | `density gradient` = `near_density`, `far_density` | `far_density` scales every layer; `near/far` is the depth gradient's floor |
| 152 | 20 | `start distance from fog plane` | eye density (A.1.3); positive = above the plane |
| 160 | 28 | `color` (`rgb_color`, 0x00RRGGBB) | fog colour; 0 = use the planar fog colour |
| 164 | 32 | `rotation multiplier` | A.1.6 |
| 168 | 36 | `strafing multiplier` | A.1.8 |
| 172 | 40 | `zoom multiplier` | A.1.6 |
| 184 | 52 | `map scale` | texture repeats (A.1.8). The definition says "0 defaults to 1"; **no code applies that default** (see postprocess below) |
| 188 | 56 | `map` (bitmap ref; tag index at block +68) | the layer texture |
| 204 | 72 | `animation period` seconds | A.1.7; ≤ 0 = no animation |
| 212, 216 | 80, 84 | `wind velocity` lower, upper | wind speed range; upper ≤ 0 = no wind |
| 220, 224 | 88, 92 | `wind period` lower, upper | seconds between wind changes |
| 228 | 96 | `wind acceleration weight` | per-tick blend towards the target wind |
| 232 | 100 | `wind perpendicular weight` | how sharply the wind turns |

Fog block postprocess `[read]` MCC code at 0x870160 (the `fog_block` definition's proc, pointer at 0xC56508; not a function in the database), run when its second argument is 0: `opaque depth` (@104) ≤ 0 → 1; `opaque distance` (@96) ≤ 0 → 1; `layer count` clamped to [0, 4]; `wind period` lower and upper == 0 → 1. Nothing else.

Kit `[tag]` (all 18 `fog` tags; script `A/fogsurvey.py`). 11 have layers, in three presets; every one has screen `flags = 0`, multipliers 1/1/1, and `near_density ≠ far_density`:

| Fog tags (used by sbsp) | Layers | Distance | Density | Start | Colour | Scale | Map | Period | Wind vel / period / accel / perp |
|---|---|---|---|---|---|---|---|---|---|
| `levels\b30\water` (b30a, b30b), `levels\test\deathisland\water`, `levels\d20\coolant` (d20_exterior), `levels\d40\water_dirty` (d40_terrain) | 4 | 1–4 | 0.5–0.9 | 0 | 292D3D (b30, deathisland), 005351, 584F3D | 1 | `levels\c10\bitmaps\fog_noise` | 1.2 | 0.05–0.2 / 0.5–2 / 0.033 / 0.8 |
| `digsite\levels\spasm\water` (spasm) | **1** | 0–1 | 0.5–0.9 | 0 | 292D3D | 1 | same | 1.2 | same |
| `levels\a30\valley` (a30_a) | 4 | 4–7 | 0.1–0.25 | 0.25 | 45455F | 1 | same | 1.2 | same |
| `levels\c10\swamp fog` (c10_exteriora/b) | 4 | 1–6 | 0.08–0.15 | 2.5 | 454266 | 1.5 | same | 1.2 | same |
| `levels\b40\b40_machinefog`, `b40_pitfog` (b40_a1, b40_b5, c40_b5) | 4 | 1–6 | 0.08–0.15 | 2.5 | 4A8A76 | 1.5 | `levels\b40\bitmaps\b40_fog_noise` | 1.2 | none (all 0) |
| `levels\b40\b40_snowyfog` (b40_a/b/c), `levels\c40\c40_snowyfog` (c40_a/b/c) | 4 | 1–6 | 0.08–0.15 | 2.5 | B3DDD9, 0A3249 | 3 | same | 0.8 | none |

No layers: a10 `smoke`, c20 `shaft fog`, beavercreek, boardingaction `bafog`, chillout, damnation, gephyrophobia. Both maps are 5 bitmaps of 64×64 `r5g6b5` with 6 mips `[tag]`; the three colour channels of each bitmap are three animation frames (A.1.7).

### A.1.2 Who fills `render_fog.screen`, `runtime_flags`, `screen_external_intensity`

`render_player_frame` `[read]` MCC 0x826C30 zeroes `runtime_flags` (render_fog +2), then calls the two getters; `_rasterizer_window_set_fog` copies the result to 0x5632480.

| Field | Set by | Rule |
|---|---|---|
| `screen` (+72) | `structure_get_planar_fog` `[read]` MCC 0x8977E0 | Cluster has planar fog (plane or region): pointer to that fog tag's block @132, always, whether or not it has layers. Cluster has none and scenario sky 0 has an `indoor fog screen` (sky @152): pointer to that tag's block. Otherwise null |
| `runtime_flags` bit 0 (+2) | same | Set only in the sky case ("density comes from `screen_external_intensity`") |
| `fog_definition_flags` (+0) | same | Low word of the fog tag's flags, in both cases |
| `screen_external_intensity` (+76) | `scenario_get_atmospheric_fog` `[read]` MCC 0x8707E0 | Target = 1 when no sky is visible and sky 0 has an `indoor fog screen`, else 0. Eased with the other atmospheric values (R1 §5.1: snap, or move by ≤ 0.05 × camera travel); output clamped to [0, 1] |

Kit: no sky has an `indoor fog screen` (R1 §4.1), so only the planar case occurs. A cluster with fog value −1 has no fog screen.

### A.1.3 When it runs; eye density

Frame position: pass 22 of R1 §1.2. `structure_render_fog_screen` `[read]` MCC 0x893D30 (disassembly; it does not decompile): if the structure render list is valid, `begin(0)`, `structure_render_pass(…, rasterizer_environment_fog_screen_draw)`, `end`, then the same three with `begin(1)`.

Every entry point first calls the enable test, MCC 0x84AEC0 (named `rasterizer_environment_fog_screen_active` this round) `[read]`. Active when all hold:

1. `window_index <= 3` and `render_target == 1`;
2. debug drawing mode (0xC5513C) is 0 and the fog-screen toggle (0xC55155, default 1) is on;
3. `screen != null`, `layer_count > 0`, `map` index ≠ −1, `far_distance ≠ 0`, `far_density ≠ 0`;
4. the eye density below is > 0.

Eye density (`local_fog_eye_density`, MCC 0x563B4A8), with `(N, d)` = `render_fog.plane` and `depth` = `planar_maximum_depth` **as left by `_rasterizer_window_set_fog`** (R1 §5.3), `E` = camera position:

```
if runtime_flags bit 0:  density = screen_external_intensity
else:
    start = screen.start_distance_from_fog_plane
    if start == -depth:  start = 0.0001 - depth
    density = ((N·E - d) - start) / (-depth - start)        // < 0 → inactive
    density = min(1, density)
```

So density is 0 at `start` above the plane and 1 at `depth` below it. Consequences `[read]` + `[inferred]` from the window-fog rules: planar mode 2 gives 1 (plane is pushed to `z_far`, depth 1); a fog tag with flag `fog screen only` gives the constant `start/(1 + start)` (its plane is replaced by the view plane; no kit tag sets the flag).

The per-frame maths (A.1.4–A.1.8) runs once, in `begin(0)`. `begin(1)` only sets state.

### A.1.4 Per-window state and random numbers

`[read]` MCC `_rasterizer_environment_fog_screen_begin` 0x849640. Four 80-byte states at 0x563B360 (one per window) and four 52-byte matrices at 0x563B528 (last frame's `world_to_view`).

| State offset | Content |
|---|---|
| +0 | `layer_index` (word): slot that is layer 0 this frame |
| +4 | `rotation` (radians, accumulated) |
| +8 | `z` in [0, 1): fraction of one layer spacing |
| +12 + 8·s | `offset[s]` (u, v) for slot s = 0..3 |
| +44 | wind: `dir` (2 floats), +52 `speed`, +56 `target_dir` (2), +64 `target_speed`, +68 `time_of_last_change` (seconds), +72 `period`, +76 `last_tick` |

- One-time initialisation (flag 0xC55214, initially 1, cleared on first use and **never set again**): all four states zeroed; `offset[s] = (real_random, real_random)` for `s < layer_count` of the fog active at that moment; the matrices are filled with 52 bytes of the camera struct (not a matrix). A previewer should start with `previous world_to_view = current`.
- Random numbers: the local (non-deterministic) seed at MCC 0x5544538, `seed = seed × 1664525 + 1013904223`; `real_random = (seed >> 16) / 65535`; `real_random_range(a, b) = a + real_random × (b − a)`; `random_boolean = seed ≥ 0 (as signed)` after one step. Used for: initial offsets, the recycled layer's offsets (A.1.6), wind (A.1.5). Any uniform generator will do `[inferred]`.
- Slot ↔ layer: layer `i` (0 = nearest) uses slot `(i + layer_index) mod layer_count`. Offsets and animation phase belong to the slot; depth, density and texture stage belong to the layer.

### A.1.5 Wind

`[read]` MCC 0x84B340 (named `rasterizer_environment_fog_screen_wind_update`), called from `begin(0)`; MCC 0x84ADB0 `_rasterizer_environment_fog_screen_wind_get_vector` (HCEX name; stub there).

Runs when `wind_velocity_upper > 0` and at most once per game tick (`last_tick ≠ game_time_get()`):

```
w   = wind_acceleration_weight
dir = normalize(dir·(1 − w) + target_dir·w)          // length < 0.0001 → (1, 0)
speed = speed·(1 − w) + target_speed·w
if game_seconds − time_of_last_change ≥ period:
    p    = pow(real_random(), 1 − wind_perpendicular_weight)
    sign = random_boolean ? +1 : −1                   // −1 when the stepped seed is negative
    target_dir   = normalize(dir·(1 − p) + (−dir.y, dir.x)·sign·p)   // zero length → (1, 0)
    target_speed = real_random_range(wind_velocity lower, upper)
    time_of_last_change = game_seconds
    period = real_random_range(wind_period lower, upper)
```

Wind displacement for the frame: `wind = (dir.x, dir.y, 0) × speed × frame_dt` in **world** x, y. `frame_dt` = MCC 0x5632290 (the frame's real seconds, halved when a game-globals flag is set; written from the `game.c` frame function MCC 0x54C940); `game_seconds` = MCC 0x5632288 (double, `rasterizer_frame_begin`).

### A.1.6 Camera motion: rotation, zoom, layer recycling

View space `[read]` MCC `render_camera_build_frustum` 0x827C90: x = right (`forward × up`), y = up, z = **−forward**; `world_to_view` is the inverse of (right, up, −forward, camera position). `camera.vertical_field_of_view` (camera +40) is the vertical angle; the horizontal extent is `tan(fov/2) × width/height`.

```
M = world_to_view(now) ∘ translate(wind) ∘ inverse(world_to_view(previous frame))
store world_to_view(now) as previous
spacing = (far_distance − near_distance) / layer_count
aspect  = viewport height / viewport width
K       = (map_scale × 0.5) / (tan(fov × 0.5) × aspect × far_distance)

rotation += atan2(M.x_axis.y, M.x_axis.x) × rotation_multiplier     // M applied to the vector (1,0,0)
(cs, sn) = (cos rotation, sin rotation)

if far_distance − near_distance > 0.01:
    z −= zoom_multiplier × M.translation.z / spacing
    n = floor(z)
    if n > 0:  offset[(layer_index − 1) mod count] = (real_random, real_random)
    if n < 0:  offset[layer_index]                 = (real_random, real_random)
    layer_index = (layer_index − n) mod count        // unsigned 16-bit arithmetic
    z −= n                                           // must land in [0,1), else error "base z failure" and the pass is skipped
```

`M.translation.z` is how far the previous eye now sits behind the camera, so walking forward lowers `z`; when it wraps, the nearest slot becomes the farthest layer with fresh offsets. Only one slot is re-randomised even if `|n| > 1`.

### A.1.7 Bitmap animation

Per **slot** `j`, with `count` = number of bitmaps in `map` and phase table (MCC 0xB341C0) `{0, 0.7135, 0.3422, 0.5798}`:

```
if animation_period > 0:
    x = float(count × phase[j]) + game_seconds / animation_period
    frac[j]   = clamp(x − floor(x), 0, 1)
    bitmap[j] = int(floor(x)) mod count
else:
    frac[j] = 0;  bitmap[j] = j mod count
```

One bitmap per `animation period`; inside it the three colour channels are blended with quadratic Bernstein weights (A.1.8). Kit: 5 bitmaps × 1.2 s = a 6 s loop.

### A.1.8 Per layer: density, weights, texture transform

For layer `i = 0 .. layer_count − 1`, slot `k = (i + layer_index) mod count`, `f = frac[k]`:

```
dist = (i + z) × spacing + near_distance
t    = (dist − near_distance) / (far_distance − near_distance)
d    = (1 − |2t − 1|³)² × local_fog_eye_density × far_density
weights[i] = animation_period == 0 ? (0, d, 0)
                                   : ((1 − f)²·d, 2f(1 − f)·d, f²·d)       // for map R, G, B

p = M × point(0, 0, −dist)                       // the spot `dist` ahead of last frame's eye, in today's view
offset[k].u −= ( p.y·sn + p.x·cs) × K × strafing_multiplier
offset[k].v −= ( p.y·cs − p.x·sn) × K × strafing_multiplier

S = map_scale × dist / far_distance
XFORM_X[i] = ( S·cs/2,  S·sn/2 × aspect, 0, offset[k].u)
XFORM_Y[i] = (−S·sn/2,  S·cs/2 × aspect, 0, offset[k].v)
```

The quad's texcoord is its clip-space xy, so stage `i` samples at `(dot((x, y, 0, 1), XFORM_X[i]), dot((x, y, 0, 1), XFORM_Y[i]))` `[src]` `vsh/convolution.vsh`.

Layers fade in at `far_distance` and out at `near_distance` (`d` is 0 at both ends, peak in the middle). `near_density` does not enter here. The texture repeats `S` times across the screen width, i.e. a fixed world size at each layer's depth.

### A.1.9 The two sub-passes

Shaders `[read]` + `[src]`: vertex 0 `vsh/convolution.vsh` (clip-space position passed through, four texcoords from c13–c20), 12 `vsh/environment_fog_screen.vsh`, 32 `vsh/model_fog_screen.vsh`; pixel `psh/black.psh` (0), `psh/fog.psh` (4), `psh/fog_akill.psh` (5), `psh/fog_screen.psh` (6). Quad = triangle strip of 4 vertices (vertex declaration 8, 24 bytes: position, colour, texcoord): positions (−1,1), (1,1), (−1,−1), (1,−1), z 0; texcoord = position xy in the layer draw.

**`begin(pass)`** `[read]` MCC 0x849640. Pass 0 first does A.1.4–A.1.8 and loads `c13 + 2i` = `XFORM_X[i]`, `c14 + 2i` = `XFORM_Y[i]` (8 registers), then decides:

```
if near_density == far_density:  env_multipass = model_multipass = false
else: env_multipass   = !(flags & 1)
      model_multipass = !(flags & 2) && collected model groups > 0
```

Both passes then, only if `env_multipass || model_multipass`:

| Step | State / constants |
|---|---|
| (pass 0 only) clear depth to 0 | when `(flags & 3) != 3` and any of: `flags & 1`; `flags & 2` with collected models; water visible in this window (byte 0x56459C5, set by the structure water submit) with the water toggle 0xC55156 on |
| Clear destination alpha | Quad, vertex 0, pixel `black` (returns 0,0,0,0): cull 3, colour write = alpha only (8), no blend, no alpha test, depth test off, depth write off |
| State for the redraw | colour write alpha only, no blend, no alpha test, depth test on; **pass 0: ZFUNC 7 (GE), depth write on; pass 1: ZFUNC 3 (EQUAL), depth write off**; depth bias 0 |
| (pass 0 only) vertex c10 | `C_FOG_SCREEN_GRADIENT = (F, −(F·E + near_distance)) / (far_distance − near_distance)`, F = camera forward → `T0.x = (view depth − near)/(far − near)` |
| Pixel c0 | `(near_density / far_density, 1, 1, 1)` and texture 0 = `globals.rasterizer data.planar fog density` (clamp, linear); with flag bit 2: `(near_density / far_density, 0, 1, 1)`, no texture |
| Models, if `model_multipass` | Each collected group, in submit order: vertex 32, node matrices at c29+; pixel 5 (`fog_akill`) with texture 1 = base map (wrap, linear) and c11/c12 = `(u scale, 0,0,0)`, `(0, v scale, 0,0)` for a `shader_model` without `not alpha-tested`; pixel 4 (`fog`) for `shader_model` with that flag and for environment/glass shaders. First-person groups (flag 0x80) are drawn with their own projection |
| Leave pixel 4 (`fog`) bound | for the structure callback |

Collected model groups `[read]` MCC 0x84B080 / 0x84B1A0 / 0x84B190 (HCEX names `rasterizer_environment_fog_screen_model_begin` / `_submit` / `_end`): during the object pass, every **opaque** part (environment or model shader path) of a non-sky model whose position (object bounding-sphere centre) has view depth `< far_distance`; at most 128 per window (error "too many opaque model groups obscuring fog screen").

**Structure callback** `rasterizer_environment_fog_screen_draw` `[read]` MCC 0x84A800: if `env_multipass`, every visible opaque material with vertex 12 (+ shader permutation) and the bound pixel shader.

`psh/fog.psh` `[src]`: `A = lerp(1 − T0.x, 1 − lerp(c0.x, 1, tex0(T0.x, 0).b), c0.y)`. So destination alpha `A = 1 − g`, with

```
g = lerp(near_density/far_density, 1, S(clamp01(t)))        t = (view depth − near)/(far − near)
g = t (clamped by the 8-bit target)                          with `no texture-based falloff`
```

`S` = the luminance channel of `rasterizer\planar fog density` along u (same in every row) `[tag]`: 16 texels `0, 3, 11, 24, 42, 64, 88, 114, 141, 167, 191, 213, 231, 244, 252, 255` (= `(1 − cos πu)/2`), sampled bilinearly with clamp. That the a8y8 luminance arrives in `.b` is `[inferred]` from the shader comments and R1 §5.4.

**`end`** `[read]` MCC 0x84A940, with `multipass = env_multipass || model_multipass`:

| | Value |
|---|---|
| Textures | stage `i < layer_count` = `map` bitmap `bitmap[(i + layer_index) mod count]`; other stages a default 2D texture; all wrap, linear, linear mip |
| Pixel constants | c0 = `weights[0]`, **c1 = `weights[2]`, c2 = `weights[1]`**, c3 = `weights[3]` (w = 0), c4 = fog colour: `screen.color` if non-zero (bytes R,G,B ÷ 255), else `render_fog.planar_color` |
| State | cull 3; blend on, BLENDOP add; no alpha test; depth test off |
| Colour write | pass 0 with multipass: alpha only (8); otherwise RGB (7) |
| Blend | multipass: SRCBLEND 8 (INVDESTALPHA), DESTBLEND 2 (ONE); not multipass: SRCBLEND 2 (ONE), DESTBLEND 5 (SRCALPHA) |
| Draw | quad, vertex 0, pixel 6 |
| Pass 0 with multipass, after it | a second quad with pixel `black`, colour write RGB, INVDESTALPHA / ONE |

`psh/fog_screen.psh` `[src]`: `τ_i = dot(tex_i.rgb, weights[i])`; `T = Π(1 − τ_i)`; output `rgb = colour × (1 − T)`, `a = T`.

### A.1.10 Net result

`[read]` for the states, `[inferred]` for the algebra.

- **Multipass (every kit tag).** Pass 0's layer quad writes alpha only, its second quad adds black, and `begin(1)` clears alpha again: pass 0 changes no colour. Its lasting effect is on the depth buffer (optional clear, then opaque structure and collected models re-written). Pass 1 gives

  ```
  dst.rgb += colour × (1 − Π(1 − τ_i)) × (1 − A)          // additive
  ```

  with `1 − A = g(depth)` on pixels covered by redrawn geometry and 1 elsewhere (sky, anything not redrawn).
  With `flags = 0` and no water in view (the usual kit case) pass 0 re-writes the same geometry under a GE test, so depth is unchanged too, except where an alpha-tested model texel has alpha between 0.001 and the normal alpha-test reference; a previewer can skip pass 0 `[inferred]`.
- A previewer with a readable depth buffer can do it in one full-screen pass: `g` from linear view depth (g = 1 at the clear depth), then the additive term above. This equals the engine as long as depth holds exactly the opaque structure and opaque objects. Differences from the engine's redraw `[inferred]`: an object whose centre is at or beyond `far_distance` is not collected and gets `g = 1` as a whole (its near parts would get less from depth); alpha-tested `shader_model` pixels are killed at base-map alpha ≤ 0.001; only the first 128 groups count. The two flags change it: `no environment multipass` → `g = 1` on structure, and (because depth was cleared in pass 0) models get their `g` even where structure hides them; `no model multipass` → model pixels take the `g` of the structure behind them.
- **Not multipass** (`near_density == far_density`; no kit tag): the layer quad is drawn in **both** passes with ONE / SRCALPHA into RGB, i.e. `dst = F + dst × T` applied twice (`F = colour × (1 − T)`). Read from the control flow of 0x84A940; not exercised by kit data.

### A.1.11 Oddities worth knowing

- `weights[i]` for `i ≥ layer_count` are not rewritten; after a 4-layer fog, a 1-layer fog (digsite spasm) keeps stale weights for stages 1–3 against the default texture `[read]`. A previewer should zero them `[inferred]`.
- The strafe factor `K` is larger than the texture's own world density by `(width/height)²` `[inferred]` from the two formulas in A.1.8; it is what the code does.
- HCEX has only stubs for all fog-screen functions (R1 §1.2), so nothing here could be cross-checked there.

---

## A.2 Planar and atmospheric fog on everything that is not opaque structure

### A.2.1 The four vertex constants (re-verified)

`_rasterizer_window_set_fog` `[read]` MCC 0x83F4D0 (disassembly) is the **only** writer of c6–c9: of the 72 call sites of `rasterizer_dx11_set_vertex_shader_constants` (MCC 0x714890, 49 functions), 71 were parsed from decompiles and no other starts at or spans registers 6–9; the 72nd is the detail-object per-type write at c19+. It runs once per window from `_rasterizer_window_begin`. R1 §5.3's table is correct. With E = eye, F = forward, (N, d) = fog plane:

| Register | Value | `dot(P, c)` |
|---|---|---|
| c6 | `(F, −(start + F·E)) / (end − start)` | atmospheric coordinate `z` = (view depth − start)/(end − start) |
| c7 | `(−N, d) / planar opaque depth` | `x` = depth below the plane ÷ opaque depth |
| c8 | `(F, −F·E) / planar opaque distance` | `y` = view depth ÷ opaque distance |
| c9 | `(atm density, eye density, planar density, 3.0)`, first three clamped to [0, 1] | `eye density = clamp01(−(N·E − d) / opaque depth)`; `.w` is the node-index multiplier |

Substitutions made first `[read]`: atmospheric density ≤ 0 → 1; atmospheric opaque distance 0 (or toggle 0xC5515F off) → density 0, start = `z_far`, end = `2·z_far`; planar density ≤ 0 → 1; planar mode 0, or fog flag `fog screen only`, or toggle 0xC55160 off → planar density 0, mode 0, opaque distance = depth = 1, colour white, plane = `(F, F·E)`; mode 2 → plane = `(F, F·E + z_far)`, depth = 1. These write back into `global_window_parameters.fog`, which the model code and the fog screen read.

### A.2.2 The vertex fog term

Identical block ("(17) fog") in every shader that has it `[src]`:

```
a  = min(max(1 − x, 0)², 1)
b  = min(max(1 − y, 0)², 1)
X  = (1 − min(a + b, 1))²            // eye above the plane: needs depth below the plane and distance
Y  = (1 − b)²                        // eye in the fog: distance only
Pf = lerp(X, Y, c9.y) × c9.z         // planar fog amount
Af = clamp01(z) × c9.x               // atmospheric fog amount (linear)
F  = (1 − Af) × (1 − Pf)             // what survives; 1 = no fog
```

`X` and `Y` are polynomial stand-ins for the planar lookup texture's two channels (R1 §5.4). A vertex at or above the plane has `X = 0`; a vertex at least one opaque depth down has `X = Y`. In mode 2 every vertex in front of `z_far − 1` has `X = Y`, so `Pf = Y × density`.

### A.2.3 Per vertex-shader family

`[src]` for all rows; shader numbers from the MCC table 0xC55C98.

| Vertex shaders | Computes | Output |
|---|---|---|
| `transparent_generic*` (37–47, with and without `_m`) | `F` | `D0.w = F × c12.z`; `D1.xyz = |N·view| × F × c12.z`; `D1.w = (1 − |N·view|) × F × c12.z` (c12.z = the shader's fade: numeric/extern fade source) |
| `transparent_glass_*` (48–56) | `F` | `D0.w = F` |
| `transparent_plasma_m` (59) | `F` | `D0.w = brightness × F` |
| `effect`, `effect_multitexture`, `effect_multitexture_screenspace`, `effect_zsprite` (5–8) | `F` | `D0.w = F × vertex colour alpha` |
| `transparent_water_opacity(_m)`, `transparent_water_reflection(_m)` (60–63) | `saturate(z)` only: no density, no planar | `T2` / `T4` |
| `model_fogged` (25) | `Pf` only, no atmospheric | `D0.w = Pf` |
| `model`, `model_fast`, `model_scenery`, `model_ff` (26–29) | nothing | `D0.w = 0` |
| `decal` (2) | `Af` | `D1 = step(Af, 1)`; **not read by `fx/decal_shader.psh`** |
| `environment_fog` (11) | raw `z`, `y`, `x` | `T0`, `T1` for the structure fog pass (R1 §5.4) |
| `detail_object_type0/1`, `transparent_meter(_m)`, `lens_flare`, `widget`, `screen*`, `convolution`, `model_active_camouflage*`, all other `environment_*` | no fog | |

### A.2.4 Pixel stage per shader type

There is **no fog colour** for transparent geometry: fog fades it towards the neutral value of its blend function.

| Shader | How `F` is used | Source |
|---|---|---|
| `shader_transparent_chicago` | `fog` = `D0.a` (fade none), `D1.a` (perpendicular) or `D1` (parallel). alpha blend: `a × fog`; multiply, component min: `lerp(1, rgb, fog)`; double multiply: `lerp(0.5, rgb, fog)`; add, subtract, component max: `rgb × fog`; alpha-multiply add: `rgba × fog`. With extra flag bit 2 `custom edition blending` (@96) the two multiply cases become `fog + rgb × (1 − fog)` and `0.5 × (fog + rgb)` | `[src]` `fx/chicago_shader.psh`; class mapping `[read]` MCC `shader_transparent_chicago_create` 0x8FB550 |
| `shader_transparent_chicago_extended` | same shader path; pixel c0 is always `(1,1,1,0)` | `[read]` MCC 0x85E9A0 |
| `shader_transparent_generic` | The run-time compiled shader gets one extra last stage doing exactly the chicago rules on scratch 0, reading `D0.a` / `D1.a` / `D1.rgb` by fade mode; `fog_config` (pixel c16) = `(1, 0)` | `[read]` MCC `transparent_generic_shader_key_build` 0x71B7B0, `transparent_generic_preprocess` 0x71CC50; `[src]` `fx/transparent_generic_shader.psh` |
| `shader_transparent_glass` | tint: `rgb = lerp(1, tint, D0.a × intensity)`; reflection: mask × `D0.a`; diffuse: colour and alpha × `D0` | `[src]` `fx/transparent_glass_*.psh` |
| `shader_transparent_water` | Only with shader flag bit 2 `atmospheric fog` (@40): opacity pass `rgb = lerp(base, 1, fog)`, reflection `× (1 − fog)`. The flag is pixel c2.x (opacity) / c1.x (reflection) | `[read]` MCC `rasterizer_water_draw_pp` 0x8615B0; `[src]`. Kit: 2 of 11 water shaders set it (c10 `swamp_a_water`, `swamp_b_water`) `[tag]` |
| `shader_transparent_plasma` | `a = D0.a` | `[src]` |
| `shader_transparent_meter` | none | `[src]` |
| effect shaders (particles and the like) | `eff_*` variants by blend function, same rules as chicago with `D0.a` | `[src]` `fx/eff_common.h`; variant choice `[read]` MCC 0x85F3B0 case 1 |
| decals | none in the shader; layers 0–3 are drawn before the structure fog pass and are fogged by it, layer 4 is not | `[src]`, R1 §1.2 |
| detail objects | none (distance fade only, R2 §4.3) | `[src]` |

### A.2.5 Objects (`shader_model`, and `shader_environment` on an object)

`[read]` MCC `rasterizer_model_draw_model_shader_pp` 0x852CA0 (disassembly 0x853422–0x853A10), `rasterizer_model_draw_environment_shader_pp` 0x8520A0, `_rasterizer_model_begin` 0x851440, `rasterizer_model_setup_model_shader` 0x854090, `render_object` 0x82FDE0, `render_model` 0x7DC9B0; same logic in HCEX `rasterizer_model_draw_model_shader_pp` 0x8378BF80, `_rasterizer_model_begin` 0x8378B060 (names `local_planar_fog_flag`, `global_fog_enabled`, `geometry_flags` are HCEX's).

Geometry flags of a model draw (first dword of the parameters):

| Bit | Set when | Fog meaning |
|---|---|---|
| 0x1F | sky (`render_sky`) | bit 2 (4) = no fog; bit 3 (8) = depth test off; bit 4 (0x10) = sky tint rule (A.2.7) |
| 0x40 | object pass: planar mode ≠ 1, **or** the object's bounding sphere is wholly above the fog plane (`N·centre − d > bounding radius`, radius = object tag @4) | "no planar fog unless the eye is below the plane" |
| 0x80 | first-person weapon | own projection; no fog rule of its own |

```
local_planar_fog_flag = planar_mode != 0 && !(flags & 4) && ( !(flags & 0x40) || N·E − d < 0 )
```

Vertex shader: shader flag `true atmospheric fog` → 28; else `local_planar_fog_flag` → **25 (`model_fogged`)**; else point lights → 26; else 28 or 29 (single node, no multipurpose/self-illumination/change colour, no reflection → 29).

Pixel technique: without `true atmospheric fog`, the "ComplexFog" techniques (index + 6, or + 12 with a detail mask). Per-draw pixel constants (cbuffer order: 0 change colour, 1–3 fog corrections, 4 self-illumination, 5 alpha ref, 6 fog colour):

```
blend = clamp01((N·E − d) / atmospheric_maximum_distance);  = 1 with fog flag `atmosphere dominant`
A     = clamp01((depth_of_object − start) / (end − start)) × atmospheric_maximum_density
        // depth_of_object = F · (object position − E): one value per object (bounding-sphere centre;
        // the camera itself for first person and sky)
mix   = planar_color × blend + atmospheric_color × (1 − blend)
t     = planar_color − mix × A

c_fog_color_correction_0 = (clamp01(t),  1 − A)
c_fog_color_correction_E = (clamp01(−t), 1)
c_fog_color_correction_1 = (atmospheric_color × A, 1)
c_fog_color              = (atmospheric_color, 0)
```

When the model-fog toggle (0xC551D8, default 1) is off or `flags & 4`: `(0,0,0,1)`, 0, 0. Pixel `[src]` `fx/model_common.h`, with `Pf = D0.a`:

```
rgb = lerp(lit × c0.a, c0.rgb, Pf) + saturate(c1.rgb − Pf × cE.rgb)
    = lit × (1 − A)(1 − Pf) + atmospheric_color × A + Pf × (planar_color − mix × A)      // while t ≥ 0
```

That is the structure fog pass's combination (R1 §5.4) with the atmospheric amount taken once per object and the planar amount per vertex.

### A.2.6 No fixed-function fog emulation

`[read]` MCC `rasterizer_dx9_set_render_state` 0x717DC0 and its table at 0xC3F888 (30 entries of 20 bytes: state, storage, setter, getter, dirty flag):

- `D3DRS_FOGENABLE` (28) has an entry whose setter (0x715340) only stores the value in a dword shared with states 15, 24, 25 and 137. All 27 literal call sites pass 0 (every `*_begin` listed in R1/R2 "fog off", the chicago and group draws, shadows, water bump). The only reader of cached states (0x717AD0, named `rasterizer_dx9_get_render_state`) is called for 15 and 24 only (8 sites). So "fog off" is a no-op.
- `D3DRS_FOGCOLOR` (34) has **no** table entry (a call would assert) and no call site.
- Fog reaches pixels only through: the vertex outputs of A.2.3; per-draw pixel constants (A.2.5 for objects; chicago c0 and the generic stage constant for the sky rule; water c2.x/c1.x); the structure fog pass (R1 §5.4); the fog screen (A.1). There is no per-window fog colour register; the atmospheric colour is also the clear colour.

### A.2.7 Exceptions

| Case | Rule | Evidence |
|---|---|---|
| `shader_model` flag bit 4 `true atmospheric fog` (@40) | Vertex 28, non-"ComplexFog" technique: `rgb = lerp(lit, c_fog_color, D0.a)` with `D0.a = 0` → **no fog at all**. (The three correction constants are loaded from an unrelated leftover value; the technique does not read them.) No kit `shader_model` (540) sets it | `[read]` 0x852CA0, 0x854090; `[src]`; `[tag]` |
| `shader_environment` flag bit 2 `true atmospheric fog` (@40) | Read only when the shader is on an **object**: same effect, no fog. No structure pass reads it: the instruction scan `test byte ptr [reg+28h], 4` over `.text` has no hit in the `_rasterizer_environment_*` range 0x847000–0x84F000 (other encodings not scanned). No kit `shader_environment` (333) sets it | `[read]` 0x8520A0; `[tag]` |
| Sky, opaque parts | `flags & 4` → no fog; `flags & 8` → `ZENABLE = 0` (no depth test or write); normal projection | `[read]` 0x852CA0, 0x8520A0 |
| Sky, transparent parts | Depth test off, frustum z (1/256, 4096) (R1 §4.3). Vertex fog runs but the scaled sky sits within a few units of the eye, so `F ≈ 1` `[inferred]`. **Chicago and generic with blend function `alpha blend`**: the fade stage is replaced by `rgb = lerp(rgb, planar_color, eye density × planar maximum density)`, eye density = `clamp01(−(N·E − d)/opaque depth)`: the sky takes the planar fog colour as the eye sinks into fog. Chicago: fade mode 3, pixel c0 = (colour, amount). Generic: stage constant 0 of the extra stage, `fog_config = (1, 1)`. Other blend functions and chicago extended: no tint | `[read]` 0x85DF50, 0x71CC50, 0x85E9A0; `[src]` |
| Effect shader in a transparent group with `flags & 4` | Variant without a blend suffix: `D0.a` unused, no fog, no vertex alpha | `[read]` 0x85F3B0 |
| First person | Position = camera → `A = 0`. `model_fogged` whenever planar fog is on, but the vertices are at the eye so `Pf ≈ 0` `[inferred]`. Collected for the fog screen | `[read]` 0x5CA860 call sites, 0x851440 |
| Decals, detail objects "fog off" | The dead `FOGENABLE = 0` call (A.2.6) | `[read]` |
| Water without `atmospheric fog` | No fog of any kind (its vertex shaders have no planar term) | `[src]` |
| Fog flag `atmosphere dominant` | `blend = 1` in A.2.5, as in the structure pass | `[read]` |

`structure_render_set_fog_offset` `[read]` MCC 0x894310 and material flag bit 1 `fog plane`: `structure_get_planar_fog` passes `N × (fog tag @4 × 0.0)`, i.e. zero, each frame; `structure_render_pass` (MCC 0x893EA0) hands that vector to the transparent submit for materials with the flag, and a zero vector otherwise. **No effect in MCC**; the plane itself is also offset by 0.

### A.2.8 What to load

`z_far` after R1 §5.3's clamps. "Object constants" = A.2.5.

| Case | c6 | c7 | c8 | c9.xyz | Object constants | Clear colour |
|---|---|---|---|---|---|---|
| No fog (sky opaque distance 0, cluster fog −1) | `(F, −(z_far + F·E)) / z_far` | `(−F, F·E)` | `(F, −F·E)` | 0, 0, 0 | `A = 0`: `(1,1,1, 1)`, 0, 0 | sky fog colour |
| Atmospheric only | `(F, −(start + F·E)) / (end − start)`, `end = max(opaque, start + 0.0001)` | as above | as above | density, 0, 0 | `blend = 0`, `planar_color` = white: `(1 − atm×A, 1 − A)`, 0, `atm × A` | atmospheric colour |
| Planar, eye above the plane (mode 1) | as the row that applies above | `(−N, d) / opaque depth` | `(F, −F·E) / opaque distance` | atm density, 0, planar density | full formula; `blend > 0` | atmospheric colour |
| Eye inside the fog (mode 1) | same | same | same | atm density, `clamp01((d − N·E)/opaque depth)`, planar density | full formula; `blend = 0` unless `atmosphere dominant` | atmospheric colour |
| Planar mode 2 | same | `(−F, F·E + z_far)` | `(F, −F·E) / opaque distance` | atm density, 1, planar density | plane = `(F, F·E + z_far)` → `blend = 0`; objects use `model_fogged` | atmospheric colour |

c9.w = 3 always. The no-fog row gives `F = 1` exactly like all-zero c6–c8 with `c9.xyz = 0`. Indoors the planar opaque distance is first capped to the atmospheric one (R1 §5.3).

### A.2.9 The previewer today, and what must change

`[read]` Baboon `src/app/model_preview/dx9/stage/` and `ce/shaders/`: the CE vertex stages are hand-written GLSL, not the kit `.vsh`. `ce_transparent.glsl` writes `v_color0.a = fade` and `v_color1 = (face, face, face, 1 − face) × fade`, i.e. `F = 1`; the model stage writes `v_color0.a = 0`; `ce/shaders/model.rs` loads `c_fog_color_correction_0 = (0,0,0,1)`, `_E = _1 = 0`, `c_fog_color = 0`; `ce/shaders/transparent.rs` already appends the engine's fade stage and sets `fog_config = (1, 0)`. That is exactly the engine's no-fog state: correct for a lone object, and in a level it draws every object and transparent surface unfogged.

Needed for a level:

1. Four per-view uniforms (c6–c8 and c9.xyz) from A.2.8.
2. The `F` block of A.2.2 in the transparent, glass, plasma and effect vertex stages, multiplied into the existing `v_color0.a` / `v_color1`; `saturate(z)` into the water stages' `T2`/`T4` plus the water flag constant.
3. A `model_fogged` variant of the model stage (`v_color0.a = Pf`) chosen by `local_planar_fog_flag`, and the four per-object pixel constants of A.2.5.
4. The sky rule for alpha-blend chicago/generic sky shaders (A.2.7) if the camera can be inside planar fog.
5. The fog screen (A.1.10) when the eye density is above 0.

---

## A — Closed from the R1/R2 open-question lists

- **R1 #1** (fog screen layer maths): A.1.
- **R1 #2** (per-vertex fog in transparent and model shaders): A.2.1–A.2.5, A.2.8.
- **R1 #11** (`true atmospheric fog` on `shader_environment`): read only on objects, where it switches fog off; same for the `shader_model` flag; unused by kit tags (A.2.7).
- **R1 #12** (opaque sky parts): depth test off, no depth write, no fog, normal projection (A.2.7).
- **R1 #13** (extra `render_window` argument): byte +6 of the window parameters (MCC 0x563229E); its only reader is a `render_debug.c` function (MCC 0x82EB10) that draws structure collision debug geometry when a debug toggle is on and the camera is outside the BSP. No effect on normal rendering. `[read]`
- **R1 §5.3** fog constants: re-verified from disassembly; unchanged.
- R2 §5.3's note that `decal.vsh` zeroes `D1` when fogged: `D1` is not read by the MCC pixel shader (A.2.3).

## A — Still open

| Item | What was tried |
|---|---|
| Fog on particles, contrails and weather as drawn at pass 17 (which variants, any per-system switch) | Only the vertex shaders, `eff_common.h` and the transparent-group case for effect shaders were read; the particle draw functions were not |
| Glass draw functions in MCC | Fog there is `[src]` only (vertex `F` into `D0.a`); the three `rasterizer_glass_draw_*_pp` bodies were not read for fog-related constants |
| Channel layout of an a8y8 bitmap in the MCC texture (luminance in `.b`) | Inferred from the shaders; the bitmap upload code was not read |
| Content of the default 2D texture bound to unused fog-screen stages (MCC 0xC55114) | Creation site seen (`rasterizer_filthy_bitmap_default_initialize`), pixels not dumped; irrelevant when unused weights are zero |
| Not-multipass fog screen drawn twice | Read from control flow only; no kit tag reaches it |
| `shader_environment` `true atmospheric fog` in structure passes | One instruction encoding scanned (A.2.7), plus R1's reading of the pass functions; not exhaustive |
| HCEX `_rasterizer_model_begin` appears to compute planar gradient values per model (lines with `1/planar_maximum_depth`) that MCC's does not | Seen in the HCEX decompile, not followed; MCC is the behaviour documented |

## A — Functions named this round (MCC database; 30)

| Name | MCC | HCEX | Kind |
|---|---|---|---|
| `rasterizer_environment_fog_screen_active` | 0x84AEC0 | none | descriptive |
| `rasterizer_environment_fog_screen_wind_update` | 0x84B340 | none | descriptive |
| `_rasterizer_environment_fog_screen_wind_get_vector` | 0x84ADB0 | 0x8378FF98 (stub) | HCEX name, by call chain |
| `rasterizer_environment_fog_screen_wind_get_vector` | 0x834340 | 0x836A6330 | HCEX name, by call chain |
| `rasterizer_environment_fog_screen_model_begin` | 0x84B080 | 0x8378FFB8 (stub) | HCEX name; caller matches (`_rasterizer_model_begin`) |
| `rasterizer_environment_fog_screen_model_submit` | 0x84B1A0 | 0x8378FFC0 (stub) | HCEX name, by role |
| `rasterizer_environment_fog_screen_model_end` | 0x84B190 | 0x8378FFC8 (stub) | HCEX name; caller matches |
| `rasterizer_environment_fog_screen_initialize` | 0x84AE70 | 0x8378FA20 (stub) | HCEX name; caller matches |
| `rasterizer_environment_fog_screen_dispose` | 0x84AE50 | 0x8378FA38 (stub) | HCEX name; caller matches |
| `rasterizer_environment_fog_screen_window_begin` | 0x84B6E0 | 0x8378FA28 (stub) | HCEX name, by role |
| `_rasterizer_model_begin` | 0x851440 | 0x8378B060 | HCEX name; asserts and fog-flag formula match |
| `_rasterizer_model_draw` | 0x8516E0 | 0x8378D270 | HCEX name; asserts and callees match |
| `rasterizer_model_end` | 0x834980 | 0x836A6168 (body 0x8378D180) | HCEX name; MCC has the body inline |
| `rasterizer_model_draw_model_shader_pp` | 0x852CA0 | 0x8378BF80 | HCEX name; structure matches |
| `rasterizer_model_draw_environment_shader_pp` | 0x8520A0 | 0x8378B800 | HCEX name; structure matches |
| `rasterizer_model_setup_model_shader` | 0x854090 | 0x8378B588 | HCEX name; body matches |
| `rasterizer_models_initialize_pipeline` | 0x8541C0 | 0x8378D218 | HCEX name, by role |
| `rasterizer_dx11_quad_buffer_draw` | 0x846100 | none | descriptive |
| `matrix4x3_inverse` | 0x7B1E70 | 0x837055F0 | HCEX name, by maths |
| `matrix4x3_multiply` | 0x7B2350 | 0x83706910 | HCEX name (thunk in both) |
| `matrix4x3_multiply_body` | 0x7B2360 | (`matrix4x3_multiply_vmx`) | descriptive |
| `real_random` | 0x486B90 | not looked up | name from the string in the function |
| `real_random_range` | 0x47F300 | not looked up | name from the string in the function |
| `game_time_get` | 0x580570 | 0x8369A868 | HCEX name; returns `local_time` (+12) |
| `perpendicular2d` | 0x7B7C60 | 0x836FC4A0 | HCEX name; body matches |
| `normalize2d` | 0x47DB20 | 0x8369DC80 | HCEX name; body matches |
| `scalars_interpolate` | 0x7BC0A0 | 0x836FC9F0 | HCEX name; body matches |
| `pixel32_to_real_rgb_color` | 0x4E6980 | 0x8377D8B8 | HCEX name, by maths |
| `rasterizer_dx9_get_render_state` | 0x717AD0 | none | descriptive |
| `render_debug_structure_collision_when_outside` | 0x82EB10 | none | descriptive |

Not saved by this researcher (the coordinator saves the database).

---

# B. Water and glass on structure (MCC)

Researcher B, round 3. Items 3 (`shader_transparent_water`, type 8) and 4 (`shader_transparent_glass`, type 9).
Tags as in R1 §0: `[read]` = decompiled or disassembled this round (MCC = `haloce_mcc_tag_test.exe`, HCEX = `HCEX_Release.xex`), `[tag]`, `[src]`, `[inferred]`.
Tag offsets are decimal offsets into the shader tag struct (base shader 40 bytes + group body). Render-state ids are D3D9 ids (R1 §0); blend 1 ZERO, 2 ONE, 3 SRCCOLOR, 5 SRCALPHA, 6 INVSRCALPHA, 7 DESTALPHA; cull 1 NONE, 3 CCW; colour write bits 1 R, 2 G, 4 B, 8 A.
Scratch (decompiles, disassembly, survey scripts and JSON): `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/B/`.

## B.1 What both shaders share

### B.1.1 The transparent group (MCC layout)

`transparent_geometry_group` is 172 bytes in MCC, 168 in HCEX `[read]` (MCC indexing `172 * i` in 0x83D980/0x83DD80; HCEX type `transparent_geometry_group`). MCC has one extra dword at +16; every HCEX field at ≥16 sits 4 bytes later in MCC. Offsets below are MCC.

| Offset | Field (HCEX name) | Structure submit sets it to |
|---|---|---|
| 0 | `geometry_flags` | see B.1.2 |
| 12 | `shader` | material shader |
| 20 | `shader_permutation_index` (short) | `material.shader permutation` |
| 24 | `effect` (`render_model_effect`: `type` short @24, `intensity` float @28) | type 0 |
| 64 | `model_base_map_scale` (2 floats) | (1, 1) |
| 72, 80, 84 | `dynamic_triangle_buffer_index`, `first_triangle_index`, `triangle_count` | this frame's triangle run |
| 92 | `vertex_buffers` | `material.vertex buffers` (two 20-byte entries: [0] rendered, [1] lightmap) |
| 96 | `lightmap` (`bitmap_data*`) | lightmap bitmap of the material's lightmap element, null in the `−1` element |
| 100, 104 | `node_matrices`, `node_matrix_count` | null, 0 |
| 116 | `lighting` (`render_lighting*`, 116 bytes) | frame-pool copy of `material + 40` (`rasterizer_memory_alloc_const`) |
| 124 | `z_sort` | `−dot(centroid − camera.position, camera.forward)` |
| 128 | `centroid` | `material.centroid` |
| 140 | `plane` | `material.plane` when material flag `coplanar`, else (0,0,0,0) |

`[read]` MCC `_rasterizer_environment_transparent_geometry_submit` 0x84E4C0, `structure_render_pass` 0x893EA0 (R1 dump); HCEX 0x837A8398.

`render_lighting` (HCEX type, 116 bytes) is byte-for-byte the material's block at +40 `[read]` + `[tag]`: `ambient_color` @0, `distant_light_count` @12, `distant_lights[2]` @16 (each `color` then `direction`), `point_light_count` @64 and `point_light_indices[2]` @68 (a pad in the tag at material +104; zero in all 909 kit glass and water materials), `reflection_tint_color` @76, `shadow_vector` @92, `shadow_color` @104.

### B.1.2 Geometry flags, queue or immediate

Flag names `[read]` HCEX enum: bit 0 `no_sort`, 1 `no_queue`, 2 `no_fog`, 3 `no_zbuffer`, 4 `sky`, 5 `viewspace`, 6 `atmospheric_fog_but_no_planar_fog`, 7 `first_person`, 8 `parts_define_local_nodes`, 9 `dont_skin`.

`[read]` MCC 0x84E4C0 (same in HCEX 0x837A8398):
- The structure pass hands flags 0. A non-null plane (material `coplanar`) sets bit 0 (`no_sort`). `shader_is_decal(shader)` sets bits 0–2 (value 7).
- **Bit 1 set (decal shaders): the group is not queued.** It is filled into one static group and drawn at once, inside pass 14 ("transparent structure"), in material order. `shader_is_decal` `[read]` MCC 0x8756E0: generic/chicago/chicago-extended with flags@40 bit 9, **glass with flags@40 bit 1 (`decal`)**, meter with bit 0.
- Otherwise a queued group is allocated (`rasterizer_transparent_geometry_new_group`), drawn later by `rasterizer_transparent_geometry_draw`.
- Water (type 8): marks water visible for the window (`rasterizer_water_set_visibility_for_window(1)`, read back by the fog-screen begin, researcher A). Water with shader flag bit 3 (`draw before fog`) is queued **and** drawn at once: bit 1 is set for the call, `rasterizer_transparent_geometry_group_draw` runs, the group's pending status is set back to pending, bit 1 is cleared. So it is drawn a second time from the queue (B.2.3).
- The `offset` argument (material flag `fog plane`) is not read by the MCC submit at all (no reference to the parameter in 0x84E4C0). The `fog plane` flag changes nothing in a transparent draw.
- Bit 0 (`no_sort`) is tested by neither the comparator (MCC 0x83D720) nor the group draw (MCC 0x85F3B0 tests bits 1, 2, 3, 5, 7, 8 only). `coplanar` therefore matters only through `plane` (water tint, B.2.5).

Sort comparator, addition to R1 §8.2 `[read]` MCC 0x83D720: for two water groups the function returns −1 whichever way they are passed (the "A is water" test comes before any depth test), and likewise for two "draw before water" groups. Water groups are **not** depth sorted among themselves; their order is whatever `qsort` leaves.

### B.1.3 Per-group state before the shader-type switch

`[read]` MCC `rasterizer_transparent_geometry_group_draw` 0x85F3B0 (0x85F6E4–0x85F80E), HCEX 0x83812BF8.

- Queued groups only (`no_queue` clear): node matrices to c29.. (identity when the group has none), then `rasterizer_dx9_set_model_lighting(group.lighting)` → c15–c25 (R2 §2.8): c15–c20 point lights (zero for structure: `point_light_count` is 0), c21/c22 = distant[0] direction/colour, c23/c24 = distant[1], c25 = ambient; a distant light is zeroed when `distant_light_count` ≤ its index `[read]` MCC 0x8403E0.
- **Immediate groups (`no_queue`: decal glass, draw-before-fog water) skip both** (`test cl,2 / jnz` at 0x85F6E4). Their vertex shaders see whatever c15–c25 the previous draw left.
- Then, for groups without `no_zbuffer`: `ZENABLE 1`, `ZWRITEENABLE 0`, `ZFUNC 7` (GREATEREQUAL, reversed depth). Decal shaders get `rasterizer_dx9_set_transparent_decal_zbias` (state 195 `DEPTHBIAS` = float 0.00005, state 175 `SLOPESCALEDEPTHBIAS` = float 0.05, data 0xC5BE70/0xC5BE74); all others `rasterizer_dx9_reset_zbias` (both 0).
- Window-level constants are already loaded: c0–c3 view-projection rows, c4 eye position, c5 eye forward, c6–c9 fog (R1 §5.3).

### B.1.4 Effects, passes, states that do nothing

- Effect table entry (16 bytes at 0xC553D0) = `{effect*, vertex shader index, name, technique count (low word) | pass count (high word)}`; a 0 count means 1. Pixel entry points are `main_T<t>_P<p>`; when there is exactly one technique and one pass the name is cut to `main` `[read]` MCC effect loader 0x85A1A0. Compiled as `ps_5_0` with macros `pc` (or `xbox`) = 1 and `PS_TGT` = `ps_5_0` `[read]` MCC 0x859E10.
- `rasterizer_dx11_effect_beginpass(effect, n)` just binds pass n's pixel shader `[read]` MCC 0x859C90. The vertex shader column of the table is not used by the water and glass draws; they set the vertex shader explicitly.
- **In MCC the render states `ALPHATESTENABLE` (15), `ALPHAREF` (24), `ALPHAFUNC` (25), `FOGENABLE` (28) and 137 (`LIGHTING`) all map to one dummy slot** (state table 0xC3F888, 30 entries of 20 bytes: handler 0x715340, storage 0x54AF4A0 for all five) `[read]`. They change nothing. Alpha test lives in the pixel shader (`clip` in `fx/_alpha_test.h`) `[src]`.
- Sampler state 8 is D3D11 `MipLODBias` (float bits), 9 is `MaxLOD` (float bits), 1/2/3 address U/V/W, 5/6/7 mag/min/mip `[read]` MCC `rasterizer_dx9_set_sampler_state` 0x717E60.
- `rasterizer_set_texture(stage, type, usage, bitmap tag index, bitmap index, effect)` `[read]` MCC 0x840EF0: bitmap = `bitmaps[bitmap index mod bitmap count]`; if the tag index is −1, or the bitmap's type is not `type` (0 2D, 2 cube; error "incompatible bitmap type in shader"), or `usage == 3` with the bump-map debug option off, it binds `rasterizer data.default 2D/3D/cube map` bitmap `usage`. The four default 2D bitmaps are black, white, grey 0x80 and (0.5, 0.5, 1.0) `[tag]` (`rasterizer\default 2d.bitmap`, 4×4 x8r8g8b8, first texels `000000`, `ffffff`, `808080`, B=ff G=80 R=80). So usage 0 = additive, 1 = multiplicative, 2 = detail, 3 = vector (R1 §2.5 had this as inferred).

### B.1.5 Load-time defaults (loose tags)

`[read]` MCC `shader_postprocess` 0x8743E0 (postprocess proc of tag group `shader`, tag-group struct 0xC59548). Runs for every shader tag at load. The default fills run only when its second argument is 0; that argument is the editor flag `[inferred]` (R2 §1.8 reads the same argument of `scenario_postprocess` that way, and R1 §11 lists the `shader_environment` fills of this function as applied in the game).

- **Shader type**: the word at +36 is set to the index of the tag's group in the table at 0xB4527C = {`sscr`, −1, `sdec`, `senv`, `soso`, `sotr`, `schi`, `scex`, `swat`, `sgla`, `smet`, `spla`} (R1 §2.4/§11 had this as inferred).
- Water: each ripple `map repeats` (@56) 0 → 1; `ripple mipmap levels` (@216) 0 → 1; `ripple scale` (@196) 0 → 1.0; `view parallel brightness` (@124) 0 → 1.0.
- Glass: **`background tint color` (@84) equal to (0,0,0) → (1,1,1)**; `background tint map scale` (@96), `bump map scale` (@188), `diffuse map scale` (@340), `diffuse detail map scale` (@360), `specular map scale` (@412), `specular detail map scale` (@432): 0 → 1.0.

## B.2 Water (`shader_transparent_water`)

### B.2.1 Tag fields the draw reads

`[read]` MCC `rasterizer_water_draw_pp` 0x8615B0, `rasterizer_water_build_bumpmap` 0x860D30; names from HCEX `_shader_transparent_water`, `shader_transparent_water_ripple`; offsets match `definitions/haloce_mcc/shader_transparent_water.json`.

| Offset | Field | Use |
|---|---|---|
| 40 | `flags`: bit 0 `base map alpha modulates reflection`, 1 `base map color modulates background`, 2 `atmospheric fog`, 3 `draw before fog` | pass choice, fog constant, frame slot |
| 76 (+12 = 88) | `base map` | opacity passes, stage 0 |
| 108 | `view perpendicular brightness` | opacity pass 0, c0 |
| 112 | `view perpendicular tint color` | reflection c0 |
| 124 | `view parallel brightness` | opacity pass 0, c1 |
| 128 | `view parallel tint color` | reflection c0 |
| 156 (+12 = 168) | `reflection map` (cube) | reflection stage 3 |
| 188 | `ripple animation angle` (radians in the tag) | reflection c10.zw |
| 192 | `ripple animation velocity` | reflection c10.zw |
| 196 | `ripple scale` | reflection c10.xy |
| 200 (+12 = 212) | `ripple maps` | bump target build, stages 0–3 |
| 216 | `ripple mipmap levels` (short) | bump target build, `MaxLOD` |
| 220 | `ripple mipmap fade factor` | bump target build, c3.a |
| 224 | `ripple mipmap detail bias` | `MipLODBias` |
| 292 | `ripples` block (max 4, 76 bytes) | bump target build |

Ripple element: `contribution factor` @4, `animation angle` @40 (radians), `animation velocity` @44, `map offset` @48 (2 floats), `map repeats` @56 (short), `map index` @58 (short).

Not read by either function: the base shader's radiosity fields, the group's `lightmap` (+96) and `lighting` (+116). **Water uses neither the lightmap nor the material lighting block**: the water vertex shaders read no c15–c25 `[src]`, and every kit water material sits in the `−1` lightmap element with an all-zero lighting block anyway `[tag]`.

### B.2.2 Per-frame bump target

`[read]` MCC `rasterizer_water_build_bumpmap` 0x860D30, `rasterizer_frame_begin` (call at 0x83E552), `rasterizer_primary_targets_initialize` 0x856060, `rasterizer_set_target` 0x8565D0; HCEX 0x837876F0 (same constants).

**When and from what.** `rasterizer_frame_begin` calls `rasterizer_water_set_visibility_for_frame(0)`, which sets a "needs update" flag. The first water group whose colour passes run in the frame (any window, including the mirror view) builds the target from **its own shader** and clears the flag. Every other water shader drawn that frame samples the same target with its own scale, scroll and LOD settings. The target is built once per frame, not per shader and not per window. (In the kit the two-shader levels, deathisland and spasm, use identical ripple blocks in both shaders `[tag]`.)

**Target.** Rasterizer target 8 (`__HALO_RT_TEX_SUN_WATER`): 128×128, DXGI format 87 (B8G8R8A8_UNORM), 4 mip levels, one render-target view per mip (target table 0xC552B0, 28 bytes per entry). `rasterizer_set_target(8, m, 0, 0)` selects mip m with a viewport of 128 >> m; no clear.

**Draw.** For m = 0 .. min(`ripple mipmap levels`, 4) − 1, one full-target quad:

| Item | Value |
|---|---|
| State | cull CCW, colour write RGB (7; alpha is not written), blend off, depth test off, stencil mode 0 |
| Vertex declaration / shader | 8 (position float3, colour, texcoord float2; 24 bytes) / 0 `vsh/convolution.vsh` |
| Quad (triangle strip) | (−1, 1) uv (0,0); (1, 1) uv (1,0); (−1,−1) uv (0,1); (1,−1) uv (1,1); z 0, colour white |
| Pixel shader | effect 104 `fx/transparent_water_bumpmap_convolution.psh`, `main` |
| Stage i (0..3) | `ripple maps` bitmap `ripples[i].map index` (2D, usage 3); for i ≥ ripple count the tag index passed is −1 → default vector texture. Address WRAP, mag/min/mip LINEAR |

Ripples are copied to four local elements; missing ones are zero with `map repeats` = 1. Then: if `factor[0] == 0 && factor[1] == 0`, `factor[1] = 1`; if `factor[2] == 0 && factor[3] == 0`, `factor[3] = 1` (asserts on each pair sum > 0).

Vertex constants c13–c20, two per ripple i (t = frame game time in seconds, the double at MCC 0x5632288, HCEX `global_frame_parameters.game_time_sec`):

```
c[13+2i] = (repeats_i, 0, 0, offset_i.x + velocity_i * t * cos(angle_i))
c[14+2i] = (0, repeats_i, 0, offset_i.y + velocity_i * t * sin(angle_i))
T_i = (dot((u,v,0,1), c[13+2i]), dot((u,v,0,1), c[14+2i]))          [src] convolution.vsh
```

Pixel constants c0–c3 (only the listed components are non-zero), with f_i = `contribution factor` after the defaulting above:

```
c0.a = f0 / (f0 + f1)
c1.a = f2 / (f2 + f3)
c2.a = (f0 + f1) / (f0 + f1 + f2 + f3)
c3   = (128/255, 128/255, 1, fade * m / (levels − 1))    levels > 1   (levels = tag value, not clamped to 4)
c3   = (128/255, 128/255, 1, 0)                           levels <= 1
```

Shader `[src]`: `t_i = 2*tex_i − 1`; `r0 = lerp(t0, t1, c0.a)`; `r1 = lerp(t2, t3, c1.a)`; `r0 = (lerp(r0, r1, c2.a) + 1) / 2`; `out = lerp(r0, c3, c3.a)`.

- Mip m is therefore the ripple mix faded toward the flat normal (0.502, 0.502, 1) by `fade factor × m/(levels−1)`. The source maps are sampled with their own mip chains at each target size.
- **Weights as MCC computes them.** With HLSL `lerp(a, b, s) = a + s(b − a)` the constants above weight texture 0 by `f1/(f0+f1) × (f2+f3)/Σ`, texture 1 by `f0/(f0+f1) × (f2+f3)/Σ`, texture 2 by `f3/(f2+f3) × (f0+f1)/Σ`, texture 3 by `f2/(f2+f3) × (f0+f1)/Σ`: each ripple gets its partner's share and each pair gets the other pair's share. The constants would give the plain `f_i/Σ` if `lerp`'s first two arguments were the other way round (the D3D8 `lrp` order), so the kit source looks like a port slip `[inferred]`; HCEX sets the same constants `[read]` and its pixel shader was not available. A previewer that runs the kit source with these constants reproduces MCC. Example: `spasm water` f = (0.01, 0.02, 0.05, 0.01) gives (0.444, 0.222, 0.056, 0.278), not (0.111, 0.222, 0.556, 0.111).
- Mips ≥ min(levels, 4) are not written that frame; the reflection pass never samples them (`MaxLOD`).
- After the loop: `rasterizer_set_target(window target, 0, 0, 0)` (no clear), stencil mode 2.

### B.2.3 Frame slot and depth state

`[read]` MCC 0x84E4C0, 0x8615B0 (branch at the top), `rasterizer_transparent_geometry_draw` 0x83D980; HCEX 0x83787EE0 has the same branch.

| Water group | Drawn | What | Depth test | Depth write |
|---|---|---|---|---|
| Shader flag bit 3 (`draw before fog`) | at submit, pass 14 (before the fog pass 15) | opacity + reflection (colour) | on, GE | **off** |
| The same group again | pass 18 ("transparent water"), from the queue | **depth only**: colour write 0, blend off, vertex shader 60 (`transparent_water_opacity`), null pixel shader, cull none | on, GE | **on** |
| Any other water | pass 18 | opacity + reflection | on, GE | **on** |
| Group with geometry flag `sky` (objects/sky only) | its slot | opacity + reflection, reflection drawn without blending | on, GE | off |

Rule in the code: full draw when `!(shader.flags & 8) || (group.flags & 0x12)`; depth write = `!(group.flags & 0x10) && !(shader.flags & 8)`; otherwise the depth-only draw. R1's slot finding is confirmed, with the addition that draw-before-fog water returns at pass 18 to lay down depth.

Regular water writes depth, so anything behind it drawn later (decal layer 4, detail objects, pass 21 transparents) is rejected. Kit: only `levels\c10\shaders\swamp_a_water` sets bit 3 (c10_exteriora, digsite swampthing) `[tag]`.

### B.2.4 The passes

All passes: cull none, alpha test off, depth test GE, depth write per B.2.3. Vertex declaration = the group's primary vertex type: 0 on structure (56-byte environment vertices, stream 0 only), 4 on objects. `is_model` = 1 for vertex type 4, else 0.

| # | Runs when | Effect / pixel entry | Vertex shader | Colour write | Blend |
|---|---|---|---|---|---|
| 1 | flags bit 0 | 102 `transparent_water_opacity` / `main_T0_P0` | 60 + is_model | **alpha only (8)** | off |
| 2 | flags bit 1 | 102 / `main_T0_P1` | 60 + is_model | RGB | on, ZERO, SRCCOLOR (dest × src) |
| 3 | always | 103 `transparent_water_reflection` / `main` | 62 + is_model | RGB | on unless `sky`; src = DESTALPHA if flags bit 0 else ONE; dest ONE; op ADD |

Pass 1 stores a reflection brightness in the scene target's alpha channel; pass 3 multiplies the reflection by it. The scene target must have an alpha channel.

**Passes 1 and 2 (opacity).**

| Item | Value |
|---|---|
| Stage 0 | `base map` (2D, usage 1: white when absent), bitmap = permutation mod count; address CLAMP U/V; LINEAR |
| Stage 1 (pass 1 only) | `rasterizer data.vector normalization` cube, bitmap 0; CLAMP U/V/W; LINEAR |
| Pixel constants (3 registers, both passes) | c0 = `view perpendicular brightness` in all four components; c1 = `view parallel brightness` likewise; c2 = 1.0 if flags bit 2 (`atmospheric fog`) else 0.0 |
| Vertex shader `[src]` | `T0 = uv` (no scale); `T1 = (E·tangent, E·binormal, E·normal)` with `E = c4 − position` (not normalised); `T2 = saturate(dot(position, c6))` |
| Pass 1 `[src]` | `out.a = lerp(c1.a, c0.a, cube(T1).b) × base.a` |
| Pass 2 `[src]` | `out = lerp(base, lerp(base, 1, T2), c2.x)` |

`cube(T1).b` is the raw texel, 0.5 + 0.5·cos(angle between eye and normal) `[inferred]` from the cube's content; the shader does not expand it, so for an eye on the normal's side the brightness runs from the midpoint of the two values (grazing) to `perpendicular` (head-on) and never reaches `parallel` `[src]`.

**Pass 3 (reflection).**

| Item | Value |
|---|---|
| Vertex constants c10–c12 | c10 = (`ripple scale`, `ripple scale`, `velocity × t × cos(angle)`, `velocity × t × sin(angle)`) from @196, @192, @188; c11 = c12 = 0 |
| Stage 0 | rasterizer target 8 (all mips); address WRAP U/V; mag/min/mip LINEAR; `MaxLOD` = min(`ripple mipmap levels`, 4) − 1; `MipLODBias` = min(log2(back-buffer height / 480) − `ripple mipmap detail bias`, 3.0), reset to 0 after the pass |
| Stage 3 | `reflection map` (cube, usage 0: black when absent); CLAMP U/V/W; LINEAR |
| Pixel constants (2 registers) | c0 = tint (below), alpha 0; c1 = 1.0 if flags bit 2 else 0.0 |
| Vertex shader `[src]` | `T0 = uv × c10.xy + c10.zw`; T1..T3 = rows (tangent.x, binormal.x, normal.x), (…y), (…z); T1.w, T2.w, T3.w = `E = c4 − position`; `T4 = saturate(dot(position, c6))` |
| Pixel shader `[src]` | `b = lerp(−128/127, 1, tex0(T0).rgb)`; `N = (dot(T1.xyz, b), dot(T2.xyz, b), dot(T3.xyz, b))`; `R = 2 (N·E)/(N·N) N − E`; `t3 = cube(R)`; `r = lerp(t3^8, t3, c0)`; `out = lerp(r, (1 − T4) r, c1.x)` |

The back-buffer height is `rasterizer_globals.screen_bounds` (shorts at MCC 0xC550DC/0xC550E0, written each frame from the swap chain size). The bias has a third addend, a static float at 0x5645A28 that nothing writes (0).

### B.2.5 Brightness, tint, and the two "fresnel" terms

- **Brightness** (`view perpendicular/parallel brightness`) acts only through pass 1, so only when flags bit 0 is set, and per pixel (formula above), multiplied by the base map's alpha. Without bit 0 the reflection is added at full strength and the two brightness fields do nothing.
- **Tint** is one constant per group, not per pixel `[read]` MCC 0x8615B0 (0x861D4C–0x861E6A), HCEX the same:

```
if length(group.plane.normal) <= 0:  c0 = (1, 1, 1, 0)
else: k = clamp(−dot(group.plane.normal, camera.forward), 0, 1)
      c0.rgb = parallel_tint * (1 − k) + perpendicular_tint * k ;  c0.a = 0
```

  The tint is a blend selector, not a multiplier: tint 1 keeps the cube sample, tint 0 gives its 8th power (highlights only) `[src]`.
- `group.plane` is `material.plane` only for materials flagged `coplanar`. For the one kit water material without the flag (a30_a, `river_fronta`) and for every object, the plane is zero and c0 is white `[read]` (object submit zeroes the plane: MCC `_rasterizer_model_transparent_geometry_submit` 0x851A70) `[tag]`.
- All kit water planes have normal ≈ (0, 0, 1) `[tag]`, so k ≈ how far the camera looks down.

### B.2.6 Fog

Record for researcher A. No fog render state is touched. The vertex shaders output only the atmospheric term `saturate(dot(position, c6))`; it is not scaled by the maximum density (c9.x) and there is no planar term `[src]`. It is used only when shader flag bit 2 is set: pass 2 fades the background tint to none, pass 3 scales the reflection by (1 − fog). Pass 1 ignores fog.

### B.2.7 Object (`_m`) path against structure

Same function for both `[read]`. Differences:

| | Structure | Object |
|---|---|---|
| Vertex shaders / declaration | 60, 62 (`transparent_water_opacity`, `_reflection`) / 0 | 61, 63 (`…_m`) / 4, with node matrices at c29.. set by the group draw |
| Tint constant c0 | from `material.plane` when `coplanar` | always (1,1,1,0) |
| Bump target | the frame's single target | the same one |
| Texture scale | `model_base_map_scale` is not used by water in either path | same |
| Fog in the opacity vertex shader `[src]` | world position | `transparent_water_opacity_m.vsh` uses the **untransformed** vertex position (`V_POSITION`) for the fog dot product; `transparent_water_reflection_m.vsh` uses the transformed one |
| Geometry flags | 0 or 1 | the object's (`sky` → no depth write, reflection not blended) |

MCC against HCEX for water `[read]` (MCC 0x8615B0/0x860D30, HCEX 0x83787EE0/0x837876F0): same branch structure, pass order, blend choices, vertex constants, tint rule and bump-target constants. Differences: MCC sends a third opacity register (c2) and a second reflection register (c1) for the `atmospheric fog` flag, HCEX sends two and one; MCC computes the `MipLODBias` from the back-buffer height, the HCEX function has no log/480 computation (its inlined sampler writes were not decoded); the HCEX build quad is offset by half a texel (x from −1.0078125 to 0.9921875, y from 1.0078125 to −0.9921875) and drawn as a fan, MCC draws exactly ±1 as a strip.

### B.2.8 What a faithful structure draw needs beyond "opacity + reflection without ripples"

1. The bump target: 128×128 RGBA8 with mips, rebuilt once per frame from the first water shader drawn, mips 0..min(levels,4)−1, constants and weights of B.2.2, RGB only.
2. Reflection vertex constant c10 with `ripple scale` and the time scroll; stage 0 = that target with WRAP, trilinear, `MaxLOD` and the LOD bias of B.2.4.
3. The per-group tint constant from the material plane and the camera forward (B.2.5).
4. Pass 1 writing destination alpha only, pass 3 using DESTALPHA as source factor when flags bit 0 is set, ONE otherwise.
5. The fog constants (opacity c2, reflection c1) from flags bit 2.
6. Depth write on for regular water; the split draw (colour at pass 14 without depth write, depth-only at pass 18) for `draw before fog`.
7. The non-`_m` vertex shaders with world-space 56-byte vertices; cull none.
8. Bitmap index = `material.shader permutation` mod bitmap count for base and reflection maps (0 for every kit water material `[tag]`).
9. Slot: pass 18, after "draw before water" groups, before decal layer 4; no depth sort among water groups.

### B.2.9 Kit survey: the 9 water shaders on structure (26 materials)

`[tag]` All 26 materials: lightmap element `−1`, `shader permutation` 0, no lightmap vertices, lighting block all zero, plane normal (0,0,1) (swampthing: x up to −0.015). Material flags: 3 = `coplanar` + `fog plane`, 1 = `coplanar`, 0 = none. Every shader has 4 ripples, all with `map index` 0; every `ripple maps` tag has one 256×256 bitmap; angles are stored in radians.

| Shader | Materials: sbsp × count (material flags) | flags@40 | base map | perp / parallel brightness | perp tint | parallel tint | reflection map | ripple angle° / velocity / scale | mip levels / fade / detail bias | ripple maps |
|---|---|---|---|---|---|---|---|---|---|---|
| `digsite\levels\spasm\shaders\spasm distant water` | spasm×1 (3) | 3 | `levels\test\deathisland\bitmaps\distant water mask` (32×32 dxt1) | 0.20 / 0.30 | (0.30, 0.51, 0.49) | (0.64, 0.57, 0.68) | `levels\a30\bitmaps\reflection noise1` | 95 / 0.010 / 120 | 1 / 0.95 / 0.2 | `levels\b30\bitmaps\waves bump` (p8) |
| `digsite\levels\spasm\shaders\spasm water` | spasm×1 (3) | 3 | `digsite\levels\spasm\bitmaps\spasm_watermask` (512×512 a8r8g8b8) | 0.20 / 0.30 | (0.30, 0.51, 0.49) | (0.64, 0.57, 0.68) | `levels\a30\bitmaps\reflection noise1` | 95 / 0.010 / 120 | 1 / 0.95 / 0.2 | `levels\b30\bitmaps\waves bump` (p8) |
| `levels\a30\shaders\river_fronta` | a30_a×1 (0) | 3 | `levels\a30\bitmaps\river_cell01` (64×256 dxt3) | 0.00 / 1.00 | (1, 1, 1) | (1, 1, 1) | `levels\b30\bitmaps\reflection water` | 250 / 0.050 / 20 | 4 / 0.85 / 0.2 | `levels\a30\bitmaps\waves bump` (p8) |
| `levels\b30\shaders\water` | b30a×1 (3), deathisland×1 (3) | 1 | `levels\b30\bitmaps\water mask` (256×256 a8) | 0.10 / 1.00 | (0.30, 0.51, 0.49) | (1, 1, 1) | `levels\b30\bitmaps\reflection water` | 270 / 0.030 / 50 | 4 / 0.90 / 0.6 | `levels\b30\bitmaps\waves bump` (p8) |
| `levels\c10\shaders\swamp_a_water` | c10_exteriora×3 (1), swampthing×10 (1) | 15 | `levels\c10\bitmaps\swamp_a_water` (256×256 dxt3) | 0.10 / 1.00 | (0.65, 0.65, 0.75) | (0.30, 0.30, 0.45) | `levels\c10\bitmaps\cubemap swamp` | 0 / 0.002 / 25 | 1 / 0.95 / 0.2 | `levels\c10\bitmaps\swamp waves bump` (x8r8g8b8) |
| `levels\c10\shaders\swamp_b_water` | c10_exteriorb×4 (1) | 7 | `levels\c10\bitmaps\swamp_b_water` (256×256 dxt3) | 0.10 / 1.00 | (0.65, 0.65, 0.76) | (0.30, 0.29, 0.44) | `levels\c10\bitmaps\cubemap swamp` | 0 / 0.002 / 25 | 1 / 0.95 / 0.2 | `levels\c10\bitmaps\swamp waves bump` (x8r8g8b8) |
| `levels\d20\shaders\covenant coolant` | d20_exterior×2 (3) | 0 | none | 0.50 / 0.25 | (0.00, 0.41, 0.41) | (0.00, 0.87, 0.78) | `levels\d20\bitmaps\d20_reflection_coolant` | 270 / 0 / 10 | 4 / 0.90 / 0.6 | `levels\b30\bitmaps\waves bump` (p8) |
| `levels\test\beavercreek\shaders\beaver water` | beavercreek×1 (1) | 3 | `levels\test\beavercreek\bitmaps\beavercreek_flow` (128×256 dxt3) | 1.00 / 1.00 | (0.17, 0.22, 0.96) | (0.25, 0.31, 0.96) | `levels\a30\bitmaps\reflection noise1` | 95 / 0.050 / 4 | 1 / 0.95 / 0.2 | `levels\b30\bitmaps\waves bump` (p8) |
| `levels\test\deathisland\shaders\distant water` | deathisland×1 (3) | 1 | `levels\test\deathisland\bitmaps\distant water mask` (32×32 dxt1) | 0.10 / 1.00 | (0.30, 0.51, 0.49) | (1, 1, 1) | `levels\b30\bitmaps\reflection water` | 270 / 0.030 / 50 | 4 / 0.90 / 0.6 | `levels\b30\bitmaps\waves bump` (p8) |

All reflection maps are 64×64 dxt1 cube maps with one bitmap.

| Shader | ripples[0..3]: contribution factor, angle, velocity, map offset, map repeats |
|---|---|
| `spasm distant water`, `spasm water` | 0.01, 0°, 0.01, (0, 0), 1 ; 0.02, 120°, 0.02, (0, 0.5), 1 ; 0.05, 90°, 0.01, (0.5, 0), 1 ; 0.01, −90°, 0.02, (0, 0), 1 |
| `river_fronta` | 0.2, 0°, 0.01, (0, 0), 2 ; 0.2, 120°, 0.01, (0, 0.5), 1 ; 0.3, 30°, 0.05, (0.5, 0), 1 ; 0.3, 280°, 0.06, (0, 0), 1 |
| `water`, `distant water` | 0.3, 0°, 0.03, (0, 0), 1 ; 0.3, 120°, 0.02, (0, 0.5), 1 ; 0.3, 90°, 0.05, (0.5, 0), 1 ; 0.3, −90°, 0.025, (0, 0), 1 |
| `swamp_a_water`, `swamp_b_water` | 1, 0°, 0.08, (0, 0), 1 ; 1, 120°, 0.12, (0, 0.5), 1 ; 1, 90°, 0.15, (0.5, 0), 1 ; 1, −90°, 0.1, (0, 0), 1 |
| `covenant coolant` | 0.5, 0°, 0, (0, 0), 1 ; 0.3, 120°, 0.02, (0, 0.5), 1 ; 0.3, 90°, 0.05, (0.5, 0), 1 ; 0.3, −90°, 0.025, (0, 0), 1 |
| `beaver water` | 0.01, 0°, 0.03, (0, 0), 1 ; 0.02, 120°, 0.02, (0, 0.5), 1 ; 0.05, 90°, 0.01, (0.5, 0), 1 ; 0.01, −90°, 0.02, (0, 0), 1 |

Consequences `[tag]` + rules above: `covenant coolant` (flags 0) runs the reflection pass alone, added at full strength; `water` and `distant water` (flags 1) have no background tint pass; `swamp_a_water` is the only split draw; `swamp_a/b_water` are the only ones with the fog constant set; `river_fronta` has a white tint constant because its material is not `coplanar`.

## B.3 Glass (`shader_transparent_glass`)

### B.3.1 Tag fields the draw reads

`[read]` MCC dispatch in 0x85F3B0 (case 9, 0x8600xx–0x8601B8), `rasterizer_glass_draw_tint_pp` 0x84F2C0, `rasterizer_glass_draw_reflection_pp` 0x84ED40, `rasterizer_glass_draw_diffuse_pp` 0x84EAB0; names from HCEX `_shader_transparent_glass`.

| Offset | Field | Use |
|---|---|---|
| 40 | `flags`: bit 0 `alpha-tested`, 1 `decal`, 2 `two-sided`, 3 `bump map is specular mask` | bit 1: immediate draw + z-bias (B.1.2); bit 2: cull; bit 3: reflection |
| 84 | `background tint color` | tint c0.rgb |
| 96 | `background tint map scale` | tint c10.xy |
| 100 (+12 = 112) | `background tint map` | tint stage 0 |
| 138 | `reflection type` (0 bumped cube-map, 1 flat cube-map, 2 dynamic mirror) | reflection |
| 140, 144 | `perpendicular brightness`, `perpendicular tint color` | reflection c1 (a, rgb) |
| 156, 160 | `parallel brightness`, `parallel tint color` | reflection c2 (a, rgb) |
| 172 (+12 = 184) | `reflection map` (cube) | reflection stage 3 |
| 188 | `bump map scale` | reflection c10.xy |
| 192 (+12 = 204) | `bump map` | reflection stage 0 |
| 340 | `diffuse map scale` | diffuse c10.xy |
| 344 (+12 = 356) | `diffuse map` | diffuse stage 0 |
| 360 | `diffuse detail map scale` | diffuse c10.zw |
| 364 (+12 = 376) | `diffuse detail map` | diffuse stage 1 |

**Not read** by the dispatch or the three pass functions: flags bit 0 (`alpha-tested`), and the whole specular group (`specular map` @416, `specular detail map` @436 and their scales). In MCC "specular" on glass is only the `reflection^8` term inside the reflection pixel shaders. (Checked: every `shader + offset` read in the four functions is in the table above. The postprocess still defaults the two specular scales.)

### B.3.2 Dispatch: state, pass order, conditions

`[read]` MCC 0x85F3B0 case 9; HCEX 0x83812BF8 case 9 gives the same result (it adjusts the reflection type in the dispatch, MCC inside the reflection function).

State set once for the group: cull = NONE if flags bit 2 (`two-sided`) else CCW; colour write RGB; blend on, op ADD; sampler 0 = WRAP U/V, LINEAR mag/min/mip. Depth from B.1.3: test GE, no write; decal glass gets the transparent-decal z-bias.

```
type = reflection type
if type != 2 or (window has a mirror view  and  target is the primary scene target):
    1. tint        if background tint map present  or  tint colour != (0,0,0)
    2. reflection  if (perpendicular brightness > 0 or parallel brightness > 0)
                      and (reflection map present or type == 2)
    3. diffuse     if diffuse map present or diffuse detail map present
```

- "Window has a mirror view" is `global_window_parameters.has_mirror` (MCC byte 0x563229C; set when `render_player_frame` found and rendered a mirror, R1 §9.2).
- **A type 2 (`dynamic mirror`) glass surface draws nothing at all, not even tint or diffuse, when no mirror view was rendered this frame or while the mirror view itself is being drawn.**
- Because the postprocess turns a black tint colour white (B.1.5), condition 1 is always true in the game; a white tint with no map multiplies by 1.
- Inside the reflection function the type is adjusted: type 0 becomes 1 (flat) when flags bit 3 is set or there is no bump map.
- Order on screen: tint multiplies the background, reflection adds, diffuse alpha-blends on top.

### B.3.3 Tint pass

`[read]` MCC 0x84F2C0. HCEX 0x8378D978 draws the same thing with fixed-function texture stages and no pixel shader; MCC uses an effect.

| Item | Value |
|---|---|
| Effect / entry | 125 `fx/transparent_glass_tint.psh` / `main` |
| Vertex declaration / shader | vertex type (0 structure, 4 object) / 55 `transparent_glass_tint` (+1 object) |
| Stage 0 | `background tint map` (2D, usage 1: white when absent); sampler from the dispatch |
| Vertex constants | c10 = (`base_map_scale.x × tint map scale`, `base_map_scale.y × tint map scale`, 1, 1); c11 = 0; c12 = (0, 1, 0, 0) |
| Pixel constant c0 | (tint r, g, b, intensity); intensity = 1, or `1 − effect.intensity` when `group.effect.type == 1` (objects only) |
| Blend | ZERO, SRCCOLOR (dest × src) |
| Vertex shader `[src]` | `T0 = uv × c10.xy`; `D0.rgb = c12.x = 0`; `D0.a = (1 − Af)(1 − Pf)` (B.3.7) |
| Pixel shader `[src]` | `a = D0.a × c0.a`; `rgb = a × (tex0 × c0.rgb) + (1 − a)`; `clip(a − 0.001)` |

### B.3.4 Reflection pass

`[read]` MCC 0x84ED40; HCEX 0x8378DBC8. **One pass in both builds**; there is no two-pass form. HCEX sends the group intensity in all four components of the fourth constant; MCC uses that register for three switches (below).

| Type after adjustment | Effect (`fx/`) | Vertex shader (structure / object) | Live in MCC when |
|---|---|---|---|
| 0 bumped | 106 `transparent_glass_reflection_bumped` | 50 / 51 | type 0, a bump map, flags bit 3 clear |
| 1 flat | 107 `transparent_glass_reflection_flat` | 52 / 53 | type 1; or type 0 without a bump map or with flags bit 3 |
| 2 mirror | 108 `transparent_glass_reflection_mirror` | 54 (structure only) | type 2 and the dispatch condition of B.3.2 |

(For an object with type 2 the code would select index 55, the tint vertex shader; mirrors exist only on structure.)

Pixel constants, one register each, all three effects:

| Register (`cbuffer` name) | Value |
|---|---|
| c0 `c_eye_forward` | (−camera.forward, 1) |
| c1 `c_view_perpendicular_color` | (`perpendicular tint color`, `perpendicular brightness`) |
| c2 `c_view_parallel_color` | (`parallel tint color`, `parallel brightness`) |
| c3 `params` | x = intensity (1, or `1 − effect.intensity` for effect type 1); y = 1 if there is no bump map else 0; z = 1 if flags bit 3 else 0; w = 0 |

Vertex constants: c10 = (`base_map_scale.x × bump map scale`, `base_map_scale.y × bump map scale`, viewport width / 2, viewport height / 2); c11 = 0; c12 = (0, 1, 0, 0). The MCC mirror vertex shader does not use c10.zw `[src]`.

| Stage | Texture | Sampler |
|---|---|---|
| 0 | `bump map` (2D, usage 3: flat-normal default when absent) | WRAP, LINEAR (dispatch) |
| 1 | `rasterizer data.vector normalization` cube, bitmap 0 | CLAMP U/V/W; mag LINEAR, min POINT, mip POINT |
| 2 | the same cube | same |
| 3, types 0/1 | `reflection map` (cube, usage 0) | CLAMP U/V/W; mag/min/mip LINEAR |
| 3, type 2 | rasterizer target 2 (the mirror view) | CLAMP U/V; mag/min LINEAR, mip POINT |

Blend: SRCALPHA, ONE. The pixel shaders return alpha 1, so the pass is additive.

Pixel maths `[src]` (common tail): `refl` = stage 3 sample; `d = dot(N, E)²`; `atten = lerp(c2.a, c1.a, d)`; `tint = lerp(c2.rgb, c1.rgb, d)`; `out = lerp(refl^8, refl, tint) × atten × mask`.

| Effect | N, E | Lookup | mask |
|---|---|---|---|
| bumped | `E` = normalised eye vector (c4 − position, per vertex); `N` = normalised tangent-frame transform of `2·bump − 1` | cube at `normalize(2 (N·E) N − E)` | `D0.a × params.x` |
| flat | `params.y = 0`: `E` = cube-normalised (−forward) in tangent space, `N = 2·bump − 1`. `params.y = 1`: `E = c0.xyz`, `N` = cube-normalised vertex normal | cube at the per-vertex vector `2 (E_v·n) n − E_v`, `E_v` = c4 − position | `lerp(D0.a × params.x, bump.rgb, params.z)` |
| mirror | as flat | stage 3 at `T3.xy / T3.w` with `T3 = (x + w, y + w, 2w, 2w)` of the clip position, i.e. ((x/w + 1)/2, (y/w + 1)/2) | as flat |

`D0.a` is the fog factor (B.3.7). With `params.z = 1` the mask ignores it. No kit structure glass sets flags bit 3 `[tag]`.

### B.3.5 Diffuse pass, lightmap, lighting block

`[read]` MCC 0x84EAB0, `rasterizer_transparent_geometry_group_draw_internal` 0x860AD0; HCEX 0x8378E410.

| Item | With a lightmap (`group.lightmap != null`) | Without |
|---|---|---|
| Effect 109 `fx/transparent_glass_diffuse.psh` | pass 1, `main_T0_P1` | pass 0, `main_T0_P0` |
| Vertex declaration (structure) | 2: stream 0 rendered vertices, stream 1 lightmap vertices (`vertex_buffers[1]`) | 0 |
| Vertex declaration (object) | — | 4 |
| Vertex shader | 48 `transparent_glass_diffuse_light` | 48 (structure), 49 `…_m` (object) |
| Stage 2 | the lightmap bitmap; CLAMP U/V; LINEAR | unset |

Common: stage 0 = `diffuse map` (2D, usage 1: white), sampler from the dispatch; stage 1 = `diffuse detail map` (2D, usage 2: grey), WRAP, LINEAR. Vertex constants c10 = (`base_map_scale × diffuse map scale`, `base_map_scale × diffuse detail map scale`) as (x, y, z, w); c11 = 0; c12 = (0, 1, 0, 0). No pixel constants. Blend SRCALPHA, INVSRCALPHA.

Vertex shader `[src]` (`transparent_glass_diffuse_light.vsh`): `T0 = uv × c10.xy`, `T1 = uv × c10.zw`, `T2` = lightmap texcoord (stream 1);

```
D0.rgb = saturate( c25                                   ambient
                 + point light 0 + point light 1         c15..c20 (zero on queued structure groups)
                 + saturate(dot(N, −c21)) × c22          distant light 0
                 + saturate(dot(N, −c23)) × c24 )        distant light 1
D0.a   = saturate((1 − Af)(1 − Pf))                      fog factor
```

Pixel shaders `[src]`: `r = tex0 × tex1`; `r.rgb = saturate(2 × r.rgb)`; then
- pass 1 (lightmap): `rgb = r.rgb × saturate(lightmap.rgb + D0.rgb)`, `a = r.a × D0.a`;
- pass 0: `rgba = r × D0`;
- both: `clip(a − 0.001)`.

**So on structure both inputs enter the diffuse pass and nothing else.** The material's 116-byte lighting block arrives as c21–c25 (set by the group draw, B.1.3) and lights the glass per vertex from its normal; the lightmap is **added** to that before the multiply. The reflection tint, shadow vector and shadow colour of the block are not used by glass. Tint and reflection passes use neither input.

Kit `[tag]` (883 structure glass materials, all `shader permutation` 0): the 766 in lit lightmap elements all have lightmap vertices and a non-zero lighting block with 2 distant lights (9 distinct blocks; 559 are ambient 0.2 + (0.4, 0.4, 0.4) from direction (0, 0, −1); 130 are ambient 0.2 + white from (−0.58, −0.58, −0.58) + (0.4, 0.4, 0.5)); the 117 in `−1` elements have an all-zero block, so for the queued ones (80; the other 37 are decal glass, below) pass 0 gives black at the diffuse alpha.

**Decal glass is the exception.** It is drawn immediately (B.1.2) and the group draw does not load its lighting (B.1.3), so c15–c25 hold whatever the last lit draw left `[read]`. Kit: `levels\b40\shaders\b40_ctrlglass` (113 materials) and `b40_ctrlglassb` (6), in 26 sbsps `[tag]`. These also draw at pass 14, before the structure fog pass, rather than in the sorted pass 21. Using the material's own block for them in a previewer is a choice, not the engine's behaviour `[inferred]`.

### B.3.6 Object (`_m`) path against structure

| | Structure | Object |
|---|---|---|
| Vertex shaders | tint 55, reflection 50/52/54, diffuse 48 | 56, 51/53, 49; node matrices at c29.. |
| Declaration | 0, or 2 for diffuse with a lightmap | 4 |
| Diffuse pass | pass 1 with lightmap when the material is in a lit element, else pass 0 | always pass 0 (`group.lightmap` is null, MCC 0x851A70) |
| Lighting c15–c25 | material block (2 distant lights + ambient, no point lights) | the object's `render_lighting`, including point lights |
| `base_map_scale` in c10 | (1, 1) | the model's base map scale |
| Intensity (tint c0.a, reflection `params.x`) | 1 | `1 − effect.intensity` when the group's effect type is 1 |
| Mirror type | live with a mirror view | not meaningful |

### B.3.7 Fog

Record for researcher A. The dispatch sets `FOGENABLE 0` (a no-op in MCC, B.1.4). All glass vertex shaders run the 17-instruction vertex fog block and output `D0.a = (1 − Af × c9.x) × (1 − Pf × c9.z)` with Af = `dot(position, c6)` and Pf built from c7, c8 and c9.y `[src]`. Glass is never blended toward a fog colour: the factor fades the tint toward no tint, scales the reflection (through the mask, except with flags bit 3) and scales the diffuse alpha.

### B.3.8 Kit survey: the 13 glass shaders on structure

`[tag]` Scales shown are the tag values (0 becomes 1 at load). No shader has a tint map or sets flags bit 0 or 3. `specular map` is set on three (`b40_ctrlglass`, `b40_ctrlglassb`, `b40_floorglass`, each to the cube map `cube map forerunner interiors`) and is unused.

| Shader | Materials (lit) / sbsps | flags@40 | tint colour | refl type | perp / parallel brightness | perp tint | parallel tint | reflection map | bump map × scale | diffuse map × scale | detail map × scale |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `levels\a10\shaders\burn monitor huge` | 1 (1) / 1 | 4 two-sided | (0.78, 0.77, 0.73) | bumped | 0.15 / 0.05 | (0.82, 0.79, 0.62) | (0.50, 0.50, 0.25) | `cube map pillar controls` | `steel bump` × 0 | `burn monitor huge` × 1 | — |
| `levels\a50\shaders\covenant glass floor` | 3 (3) / 3 | 0 | (0, 0, 0) | bumped | 0 / 0 | (0, 0, 0) | (0, 0, 0) | — | — | — | — |
| `levels\b30\shaders\glass floor` | 264 (247) / 18 | 0 | (0.45, 0.62, 0.67) | flat | 0.75 / 0.65 | (0.37, 0.51, 0.62) | (0.61, 0.71, 0.79) | `cube map forerunner interiors` | `covenant metal generic bump` × 0 | `glass` × 1 | — |
| `levels\b30\shaders\glass floor dark` | 181 (181) / 8 | 0 | (0.99, 0.95, 0.69) | flat | 0.75 / 0.65 | (0.28, 0.28, 0.28) | (0.43, 0.43, 0.45) | `cube map forerunner interiors` | `covenant metal generic bump` × 4 | `glass grimy` × 1 | — |
| `levels\b30\shaders\glass floor mirror` | 8 (8) / 2 (b30a, b30b) | 0 | (0.47, 0.66, 0.65) | mirror | 0.55 / 0.45 | (0.44, 0.64, 0.66) | (0.61, 0.59, 0.41) | `cube map forerunner interiors` | — | `glass strip-mirror` × 1 | — |
| `levels\b40\shaders\b40_ctrlglass` | 113 (76) / 26 | 6 decal, two-sided | (0.69, 0.71, 0.80) | bumped | 0.30 / 0.40 | (0.27, 0.31, 0.46) | (0.67, 0.68, 0.80) | `cube map forerunner interiors` | `tech dense circuits bump` × 3 | `b40_ctrlglass` × 1 | — |
| `levels\b40\shaders\b40_ctrlglassb` | 6 (6) / 2 | 6 decal, two-sided | (0.44, 0.46, 0.54) | bumped | 0.30 / 0.40 | (0.27, 0.31, 0.46) | (0.67, 0.68, 0.80) | `cube map forerunner interiors` | `tech dense circuits bump` × 5 | `b40_ctrlglass` × 1 | — |
| `levels\b40\shaders\b40_domeglass` | 22 (11) / 2 | 4 two-sided | (0.20, 0.25, 0.45) | flat | 0.25 / 1.00 | (0.44, 0.64, 0.66) | (0.61, 0.59, 0.41) | `cube map forerunner interiors` | — | `glass grimy` × 1 | — |
| `levels\b40\shaders\b40_floorglass` | 2 (2) / 2 | 4 two-sided | (0, 0, 0) | flat | 0.60 / 0.20 | (0.41, 0.62, 0.62) | (0.24, 0.65, 0.67) | `cube map forerunner interiors` | — | `b40_bridgeglass` × 1 | `detail tech panels` × 15 |
| `levels\b40\shaders\glass floor hack` | 24 (20) / 6 | 0 | (0.45, 0.62, 0.67) | flat | 0.25 / 0.35 | (0.37, 0.51, 0.62) | (0.61, 0.71, 0.79) | `cube map forerunner interiors` | `covenant metal generic bump` × 0 | `glass grimy` × 1 | — |
| `levels\c10\shaders\c10_glass floor dark` | 24 (24) / 4 | 0 | (0.58, 0.53, 0.47) | flat | 0.65 / 0.60 | (0.40, 0.55, 0.61) | (0.60, 0.54, 0.43) | `cube map forerunner interiors` | `covenant metal generic bump` × 10 | `glass grimy` × 1 | — |
| `levels\c10\shaders\glass floor` | 234 (186) / 13 | 0 | (0.66, 0.70, 1.00) | flat | 0.55 / 0.65 | (0.44, 0.64, 0.66) | (0.61, 0.59, 0.41) | `cube map forerunner interiors` | — | `glass grimy` × 1 | — |
| `levels\test\chillout\shaders\chillout glass` | 1 (1) / 1 | 0 | (0.66, 0.70, 1.00) | flat | 0.25 / 1.00 | (0.44, 0.64, 0.66) | (0.61, 0.59, 0.41) | `cube map forerunner interiors` | — | `chillout glass` × 1 | — |

Material flags over the 883: `coplanar` on 581, none on 302. Counts by path: 764 queued (pass 21), 119 decal (pass 14); 3 shaders take the bumped effect (120 materials), 8 the flat effect (752), 1 the mirror (8); `covenant glass floor` (3) draws only a white tint (nothing visible).

## B.4 Closed from the R1/R2 open-question lists

- **R1 §13 #3** (water draw on structure): closed. B.2.
- **R1 §13 #4** (glass in MCC): closed. B.3. The MCC bodies match HCEX in structure; MCC differences are the tint effect, the reflection `params` register, and the dummy alpha-test state.
- **R1 §8.1/§8.2** details: decal-flagged groups are drawn at submit, not queued; `fog plane` reaches nothing; `no_sort` has no reader in the comparator or group draw; water groups are not depth sorted among themselves (B.1.2).
- **R1 §2.4/§11** "shader type set at load `[inferred]`": now `[read]`, `shader_postprocess` (B.1.5), with the water and glass default fills.
- **R1 §2.5** meaning of the four default-texture usages: confirmed from the default bitmaps' texels (B.1.4).
- **R1 §13 #16** (do particles/contrails queue into the transparent sort): the shared path does. `_rasterizer_dynamic_unlit_geometry_draw` (MCC 0x846980, name from its own error string; HCEX 0x837A8CA8) always allocates a queued transparent group and has no immediate branch; its callers are in `render_contrails.c` (MCC 0x82AE60) and `render_sprite.c` (MCC 0x833950) `[read]`. Which particle systems reach it through the sprite path was not traced.

## B.5 Still open

| Question | What was tried |
|---|---|
| Is the ripple-weight swap (B.2.2) a slip in the MCC shader port? | MCC and HCEX set identical constants; the kit HLSL was read; no original Xbox/PC shader source or HCEX shader bytecode was examined. MCC's behaviour is not in doubt |
| Mirror glass lookup orientation | `transparent_glass_reflection_mirror.vsh` maps clip y to v without a flip; the mirror view render (target 2) was not read to see whether the image is stored flipped |
| What c15–c25 actually hold when decal glass draws | The skip is read (0x85F6E4); which earlier draw last wrote those registers in a real frame was not traced |
| How the transparent-decal z-bias values reach D3D11 | Raw values read (0.00005, 0.05); the handler for state 195 (0x715600) is not a function in the database and was not read |
| p8 (`format 17`) ripple maps → RGB normals | The bitmap load path was not read; the convolution shader treats the sample as `2x − 1` |
| Readers of glass flags bit 0 (`alpha-tested`) and the specular map fields elsewhere in the binary | Not read by the dispatch or the three pass functions; no whole-binary search (offsets are too common to search by immediate) |
| The extra dword at group +16 in MCC | Used only for a debug marker ("transp shader '%s'") in 0x83D980; its writer was not looked for |

## B.6 Functions named this round (MCC database)

HCEX name = matched by structure, constants, call sites and assert/error strings. 34 renames.

| Name | MCC | HCEX | Source of the name |
|---|---|---|---|
| `rasterizer_water_draw_pp` | 0x8615B0 | 0x83787EE0 | HCEX |
| `rasterizer_water_build_bumpmap` | 0x860D30 | 0x837876F0 | HCEX (and MCC error string) |
| `rasterizer_water_set_visibility_for_frame` | 0x8620B0 | 0x837876B0 | HCEX |
| `rasterizer_water_set_visibility_for_window` | 0x8620D0 | 0x837876D0 | HCEX |
| `rasterizer_water_get_visibility_for_window` | 0x862090 | 0x837876E0 | HCEX |
| `rasterizer_water_initialize_pipeline` | 0x8620A0 | 0x837889B8 | HCEX |
| `rasterizer_glass_draw_tint_pp` | 0x84F2C0 | 0x8378D978 | HCEX |
| `rasterizer_glass_draw_reflection_pp` | 0x84ED40 | 0x8378DBC8 | HCEX |
| `rasterizer_glass_draw_diffuse_pp` | 0x84EAB0 | 0x8378E410 | HCEX |
| `rasterizer_glass_initialize_pipeline` | 0x84F490 | 0x8378E770 | HCEX |
| `rasterizer_transparent_geometry_get_group_pending_status` | 0x83DD40 | 0x837684C8 | HCEX |
| `rasterizer_transparent_geometry_set_group_pending_status` | 0x83E0E0 | 0x83768540 | HCEX |
| `rasterizer_transparent_geometry_get_group_presorted_index` | 0x83DD80 | 0x83768480 | HCEX |
| `rasterizer_transparent_geometry_get_group_from_presorted_index` | 0x83DCF0 | 0x83768468 | HCEX |
| `rasterizer_transparent_geometry_get_primary_vertex_type` | 0x83DE80 | 0x837685C0 | HCEX |
| `rasterizer_transparent_geometry_next_group` | 0x83E030 | 0x83768408 | HCEX |
| `rasterizer_transparent_geometry_group_draw_internal` | 0x860AD0 | 0x838129E8 | HCEX |
| `rasterizer_transparent_geometry_groups_begin` | 0x860C40 | 0x838129C8 | HCEX |
| `_rasterizer_model_transparent_geometry_submit` | 0x851A70 | 0x8378CD18 | HCEX (and MCC error string) |
| `rasterizer_dx9_reset_zbias` | 0x83FBB0 | 0x8369D528 | HCEX |
| `rasterizer_dx9_set_decal_zbias` | 0x83FBD0 | 0x8369D498 | HCEX |
| `rasterizer_dx9_set_transparent_decal_zbias` | 0x83FC00 | 0x8369D4E0 | HCEX |
| `rasterizer_memory_alloc_const` | 0x83AF00 | 0x83791E28 | HCEX |
| `_rasterizer_dynamic_unlit_geometry_draw` | 0x846980 | 0x837A8CA8 | HCEX (and MCC error string) |
| `_rasterizer_widget_submit` | 0x862B30 | 0x83785F40 | HCEX (and MCC error string) |
| `rasterizer_dx11_effect_begin` | 0x859C00 | — | MCC check string |
| `rasterizer_dx11_effect_beginpass` | 0x859C90 | — | MCC check string |
| `rasterizer_dx11_effect_endpass` | 0x859DA0 | — | MCC check string |
| `rasterizer_dx11_effect_end` | 0x859D90 | — | MCC check string |
| `rasterizer_primary_targets_initialize` | 0x856060 | — | MCC error string |
| `shader_postprocess` | 0x8743E0 | — | descriptive (postprocess proc of group `shader`) |
| `rasterizer_set_texture_no_effect` | 0x840AC0 | 0x8369C960 (`rasterizer_set_texture`) | descriptive: MCC 0x840EF0 already carries `rasterizer_set_texture` and is HCEX's `rasterizer_set_texture_for_effect` 0x8369C818 |
| `rasterizer_dx11_effect_set_pixel_constant` | 0x859DD0 | — | descriptive |
| `rasterizer_dx11_effect_set_texture` | 0x859DB0 | — | descriptive |

---

# C. `shader_transparent_generic` in MCC; the specular-lightmap and reflection passes on `shader_environment`

Researcher C, round 3. Conventions as in R1 §0. `MCC` = `haloce_mcc_tag_test.exe`, `HCEX` = `HCEX_Release.xex`.
Scratch (decompiles, survey scripts and their output): `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/C/`.

Three results change what R1 says and are worth reading first:

1. **The specular lightmap pass draws nothing in MCC.** Its pixel constants are filled and then zeroed by a `csmemset` before the upload; with zero constants the shader's alpha is 0 and every pixel is clipped (C.2.2). This is R1 §13 #5.
2. **Reflection type 2 (`bumped radiosity`) uses effect 32 `env_reflection_bumped`, exactly like type 0**, in both builds. Effect 35 `env_reflection_radiosity` (a stub that returns red) is never selected. R1 §2.7's "2 → 35" is wrong (C.2.5).
3. **Decal-flagged transparent structure materials are not queued or sorted.** They are drawn at submission, in pass 14 (`transparent structure`), before the fog pass. 778 of the kit's 3,040 generic structure materials carry the flag (C.1.3).

---

## C.1 `shader_transparent_generic` (shader type 5)

### C.1.1 Tag fields `[tag]` (`definitions/haloce_mcc/shader_transparent_generic.json`; offsets match the MCC code and HCEX type `shader_transparent_generic`, 108 bytes)

| Offset | Field | Used by the draw |
|---|---|---|
| 0 | shader `flags` (word): bit 2 `transparent lit` | Vertex shader permutation 5 |
| 36 | shader type (pad, set at load) = 5 | Dispatch |
| 40 | `numeric counter limit` (byte) | Numeric counter (C.1.4 step 4) |
| 41 | `flags` (byte): 0 `alpha-tested`, 1 `decal`, 2 `two-sided`, 3 `first map is in screenspace`, 4 `draw before water`, 5 `ignore effect`, 6 `scale first map with distance`, 7 `numeric` | See below |
| 42 | `first map type`: 0 `2D map`, 1 `reflection cube map`, 2 `object-centered cube map`, 3 `viewer-centered cube map` | Vertex shader, texture type, `FIRST_MAP_IS_CUBE` |
| 44 | `framebuffer blend function`: 0 alpha blend, 1 multiply, 2 double multiply, 3 add, 4 subtract, 5 component min, 6 component max, 7 alpha-multiply add | Blend state and the appended final stage |
| 46 | `framebuffer fade mode`: 0 none, 1 fade when perpendicular, 2 fade when parallel | Final stage input |
| 48 | `framebuffer fade source`: 0 none, 1–4 A–D out | Vertex constant c12.z |
| 52, 56 | `lens flare spacing`, `lens flare` | Not read by the draw (structure lens flares come from the sbsp markers, R1 §9.1) |
| 72 | `extra layers` block (max 4; 16 bytes: `shader` reference) | Drawn first, each as a whole group draw |
| 84 | `maps` block (max 4; 100 bytes) | Textures 0–3 |
| 96 | `stages` block (max 7; 112 bytes) | Pixel shader key and constants |

`maps` element (100 bytes):

| Offset | Field |
|---|---|
| 0 | `flags` (word): 0 `unfiltered`, 1 `u-clamped`, 2 `v-clamped` |
| 4, 8 | `map u-scale`, `map v-scale` |
| 12, 16 | `map u-offset`, `map v-offset` |
| 20 | `map rotation` (degrees) |
| 24 | `mipmap bias` (unsupported: logs an error when non-zero, value unused) |
| 28 | `map` (bitmap reference; tag index at +40) |
| 44 | animation, HCEX type `shader_texture_animation` (56 bytes): `u-animation source` @44 (0 none, 1–4 A–D out), `function` @46, `period` @48, `phase` @52, `scale` @56; `v-` @60, 62, 64, 68, 72; `rotation-` @76, 78, 80, 84, 88 (scale in degrees); `rotation-animation center` @92 (2 reals) |

`stages` element (112 bytes):

| Offset | Field |
|---|---|
| 0 | `flags` (word): 0 `color mux`, 1 `alpha mux`, 2 `A-out controls color0 animation` |
| 4 | `color0 source` (0 none, 1–4 A–D) |
| 6, 8 | `color0 animation function`, `period` |
| 12, 28 | `color0 animation lower bound`, `upper bound` (real ARGB: a, r, g, b) |
| 44 | `color1` (real ARGB) |
| 60..74 | colour `input A`, `A mapping`, `B`, `B mapping`, `C`, `C mapping`, `D`, `D mapping` (words) |
| 76, 78 | colour `output AB`, `output AB function` (0 multiply, 1 dot product) |
| 80, 82 | colour `output CD`, `output CD function` |
| 84, 86 | colour `output AB CD mux/sum`, colour `output mapping` |
| 88..102 | alpha `input A`, `A mapping`, … `D`, `D mapping` |
| 104, 106, 108 | alpha `output AB`, `output CD`, `output AB CD mux/sum` |
| 110 | alpha `output mapping` |

Enumerations are in C.1.6; they are passed to the pixel shader unchanged.

### C.1.2 Load-time values

`[read]` MCC `shader_postprocess` 0x8743E0 (reached through the tag-group table; no code xref).

- Shader type (pad @36) = index of the tag's group in the table at MCC 0xB4527C: `sscr` 0, (none) 1, `sdec` 2, `senv` 3, `soso` 4, `sotr` 5, `schi` 6, `scex` 7, `swat` 8, `sgla` 9, `smet` 10, `spla` 11. This makes R1 §11's `[inferred]` row a `[read]`. MCC `shader_group_tag_to_type` 0x875DA0 is the same mapping as a switch (plus `seff` → 1).
- Case 5, applied when the function's second argument is 0:
  - each stage: `color0 animation period` 0 → 1;
  - each map: `u-scale` 0 → `v-scale`, then `v-scale` 0 → `u-scale`, then both 0 → 1 (so (0, 1) → (1, 1));
  - each map: `u-/v-animation scale` 0 → 1, `u-/v-/rotation-animation period` 0 → 1, `rotation-animation scale` 0 → 360.
- The defaults must be applied at run time `[inferred]`: 142 of the 160 kit structure shaders store first-map scale (0, 1) and 12 store (0, 0) `[tag]`; unpatched, those would collapse u.
- Case 6 (chicago) is the same code on the 220-byte map (scale @84/88, periods @168/184/200, scales @176/192, rotation scale @208 → 360).

### C.1.3 Where it is drawn, and the state set before the shader code runs

**Structure.** `[read]` MCC `structure_render_pass` 0x893EA0, `_rasterizer_environment_transparent_geometry_submit` 0x84E4C0.
- `structure_render_pass` passes geometry flags 0. The submit ORs bit 0 when the material has `coplanar` (a plane pointer is passed), and **ORs 7 when `shader_is_decal(shader)`** (MCC 0x8756E0: generic/chicago/chicago-extended flag bit 1; glass flags bit 1; meter flags bit 0).
- Bit 1 is `_rasterizer_geometry_no_queue_bit` (name from the assert in the same function). With it set the submit fills a static group and calls `rasterizer_transparent_geometry_group_draw` at once. So:

| Structure material | When it draws | Order |
|---|---|---|
| shader has `decal` | Pass 14, at submission | Material order within lightmap order; no sort |
| water with `draw before fog` | Pass 14 (R1 §8.1) | |
| everything else | Queued; passes 18/21 | R1 §8.2 comparator |

- Consequence `[inferred]` from the pass order and states: the fog pass (15) redraws opaque structure with depth EQUAL and blend ONE, INVSRCALPHA, so it also fogs decal-flagged transparents that sit on a surface (they do not write depth), on top of their own vertex fog.
- A structure group has: effect type 0, `model_base_map_scale` (1, 1), no node matrices, `lighting` = a copy of the material's 116-byte `render_lighting`, **`animation` = null** (no A–D function values or colours), `shader_permutation_index` = the material's `shader permutation`.

**Objects.** `[read]` MCC `_rasterizer_model_transparent_geometry_submit` 0x851A70 (HCEX 0x8378CD18), `render_model` 0x7DC9B0. Same queue, same `rasterizer_transparent_geometry_group_draw` 0x85F3B0, same case 5 → `rasterizer_dx9_transparent_generic_draw` 0x71C210 (its only caller). Differences are listed in C.1.10.

**Group struct.** MCC's `transparent_geometry_group` is HCEX's (168 bytes) with one extra dword at +16 (the shader tag index), so everything after +12 is 4 higher: 172 bytes. Offsets used below (MCC): +0 `geometry_flags`, +12 `shader`, +20 `shader_permutation_index`, +24 `effect` (type @24, intensity @28), +64 `model_base_map_scale`, +92 `vertex_buffers`, +96 `lightmap`, +116 `lighting`, +120 `animation` (`{colors*, values*}`), +124 `z_sort`, +128 `centroid`.

**State set by the group draw before the type switch** `[read]` MCC 0x85F3B0:

| State | Value |
|---|---|
| Queued groups only (bit 1 clear) | Node matrices to c29+ (one identity matrix, MCC 0xB14070, when the group has none); `rasterizer_dx9_set_model_lighting(group->lighting)` when present (c15–c25, R2 §2.8) |
| Depth | `ZENABLE` 1, `ZWRITEENABLE` 0, `ZFUNC` 7 (GE, reversed depth) |
| Geometry flag bit 3 (part of the sky's 0x1F, R1 §4.3; never on structure) | `ZENABLE` 0 and frustum z (0.00390625, 4096) instead |
| Decal shader | `rasterizer_dx9_set_transparent_decal_zbias` 0x83FC00: `DEPTHBIAS` (195) = 5e-5 (0x3851B717), `SLOPESCALEDEPTHBIAS` (175) = 0.05; otherwise both 0 |
| Passes | One, for structure. (The two-pass stencil loop needs geometry flag bit 7, which `render_model` sets from its flag bit 3; structure never has it.) |

### C.1.4 `rasterizer_dx9_transparent_generic_draw`, in order

`[read]` MCC 0x71C210 (file `rasterizer_dx9_shader_transparent_generic_draw.cpp`). HCEX has no counterpart.

1. **Extra layers first.** For each `extra layers[i]`: copy the group, set `sorted_index` = −1, replace the shader with the layer's shader, and call `rasterizer_transparent_geometry_group_draw` on the copy (any transparent type). The base shader draws after its layers.
2. **Vertex shader** = table `[vertex type][permutation]` (C.1.5); vertex declaration = vertex type.
3. **Render states:**

| D3DRS | Value |
|---|---|
| 22 `CULLMODE` | 1 (none) with `two-sided`, else 3 (CCW) |
| 168 `COLORWRITEENABLE` | 7 (RGB; destination alpha is never written) |
| 27 `ALPHABLENDENABLE` | 1 |
| 15 `ALPHATESTENABLE`, 24 `ALPHAREF` | `flags & 1`, 127. **No effect**, see C.1.9 |
| 19/20/171 | `rasterizer_set_framebuffer_blend_function(framebuffer blend function)` (C.1.8) |

4. **Numeric counter** (bitmap index for every map). Default index = `shader_permutation_index`. Only when `numeric` is set, the group has an `animation` and there is at least one map:
   - `count` = number of bitmaps in map 0's bitmap group; `limit` = `numeric counter limit`;
   - value = `animation->values[3]` (D out) if `count == 8`, else `values[0]` (A out);
   - `n = clamp(floor(value × limit + 0.5), 0, limit)`; then `n /= count`, `shader_permutation_index` times; index = `n % count`.
   - Never on structure (no animation). No kit generic shader sets `numeric` `[tag]`.
5. **Textures and samplers**, stages 0–3. Skipped entirely when the shader has no maps.
   - `i < maps.count`: `rasterizer_set_texture_no_effect(i, type, usage 0, map.map, index)` MCC 0x840AC0, `type` = cube (2) for map 0 when `first map type != 0`, else 2D (0). The bitmap used is `index % bitmap count`. A bitmap whose type differs from `type` logs "incompatible bitmap type in shader" and the default texture of the wanted type, bitmap 0, is bound instead.
   - `i >= maps.count`: default 2D texture, bitmap 0.
   - Default textures `[tag]` `rasterizer\default 2d`, `default 3d`, `default cube map` (4 bitmaps each, 4×4, x8r8g8b8): 0 = (0,0,0), 1 = (1,1,1), 2 = (0.5,0.5,0.5), 3 = (0.5,0.5,1.0); alpha 1. This replaces R1 §2.5's `[inferred]` meanings with values. Unused generic stages therefore sample opaque black.

   | D3DSAMP | 2D map | Cube first map |
   |---|---|---|
   | 1 `ADDRESSU` | 3 (clamp) with `u-clamped`, else 1 (wrap) | 3 |
   | 2 `ADDRESSV` | 3 with `v-clamped`, else 1 | 3 |
   | 3 `ADDRESSW` | 1 | 3 |
   | 5 `MAGFILTER` | 2 (linear) | 2 |
   | 6, 7 `MIN`/`MIPFILTER` | 1 (point) with `unfiltered`, else 2 | same |

6. **Texture transforms** → vertex constants c13–c20 (two rows per map), uploaded only when the shader has maps.
   - Map `i > 0`, or map 0 of a `2D map` shader: scales `su = u-scale`, `sv = v-scale`.
     - Map 0 with `scale first map with distance`: `su = −u-scale × z_sort`, `sv = −v-scale × z_sort` (`z_sort = −forward·(centroid − camera)`, so the factor is the centroid's view depth).
     - Unless it is map 0 with `first map is in screenspace`: `su ×= model_base_map_scale.x`, `sv ×= model_base_map_scale.y` (1 on structure).
     - Rows = `shader_texture_animation_evaluate(&map.animation, group->animation, su, sv, u-offset, v-offset, rotation, game_time_sec, &row_x, &row_y)`, below.
   - Map 0 of a cube shader: with `first map is in screenspace`, rows = (`frustum.view_to_world.forward`, 0) and (`view_to_world.left`, 0) (MCC 0x563233C, 0x5632348), which makes the cube vector view-space; otherwise identity (1,0,0,0), (0,1,0,0).
   - `i >= maps.count`: identity.
7. `transparent_generic_preprocess(group)` MCC 0x71CC50: c10–c12, pixel constants, pixel shader lookup and bind (C.1.5–C.1.7).
8. Draw: `rasterizer_transparent_geometry_group_draw_internal(group, false)` MCC 0x860AD0. Then `BLENDOP` back to 1.

**`shader_texture_animation_evaluate`** `[read]` MCC 0x875A00, HCEX 0x837559A0 (identical):

```
f(fn, x)  = periodic_function_evaluate(fn, x)          MCC 0x7B3D10, HCEX 0x837B6E40; fn 0 ("one") returns 1
src(s)    = animation ? animation->values[s-1] : 1     for s = 1..4; 1 when s = 0
ua = f(u_function, (u_phase + t)/u_period) * u_scale * src(u_source)
va = f(v_function, (v_phase + t)/v_period) * v_scale * src(v_source)
ra = f(r_function, (r_phase + t)/r_period) * r_scale * src(r_source)        degrees
du = (u_offset - center.x) + ua
dv = (v_offset - center.y) + va
a  = ra + rotation;   (c, s) = (1, 0) if a == 0 or a == 360, else (cos, sin)(a * pi/180)
row_x = ( c*su, -s*sv, 0,  c*du - s*dv + center.x )
row_y = ( s*su,  c*sv, 0,  c*dv + s*du + center.y )
```

Periods of 0 are read as 1 inside the function. `t` = `global_frame_parameters.game_time_sec` (double at MCC 0x5632288).

### C.1.5 Vertex shaders and vertex constants

Permutation `[read]` MCC `shader_get_vertex_shader_permutation` 0x8755C0 (types 5, 6, 7 share it):

```
p = first_map_type + 1
if first_map_type == 0 and not (flags & 8 /*first map is in screenspace*/): p = 0
if shader.flags & 4 /*transparent lit*/: p = 5
```

Table `[read]` MCC 0xAE7D48 (words, `[18 vertex types][6]`; the chicago draw has an identical copy at 0xC55EA8); numbers index the vertex-shader table 0xC55C98:

| p | Case | Vertex type 0 and 12 (environment) | Vertex type 4 (model) |
|---|---|---|---|
| 0 | 2D | 37 `transparent_generic` | 39 `transparent_generic_m` |
| 1 | 2D, screenspace | 44 `transparent_generic_screenspace` | 45 `…_screenspace_m` |
| 2 | reflection cube | 42 `transparent_generic_reflection` | 43 `…_reflection_m` |
| 3 | object-centred cube | 40 `transparent_generic_object_centered` | 41 `…_object_centered_m` |
| 4 | viewer-centred cube | 46 `transparent_generic_viewer_centered` | 47 `…_viewer_centered_m` |
| 5 | transparent lit | **−1** | 38 `transparent_generic_lit_m` |

- All other vertex types are −1. `rasterizer_dx9_set_vertex_shader(−1)` asserts (MCC 0x85C590), so `transparent lit` is unsupported on structure. The draw also asserts that a `transparent lit` shader has `first map type` 2D. No kit structure generic shader is `transparent lit`; 3 object ones are `[tag]`.

Vertex constants:

| Register | Value | Source |
|---|---|---|
| c0–c3 | view-projection rows | R1 |
| c4 | (eye position, 2.0) | `C_EYE_POSITION`, `C_TWO` `[src]` |
| c5 | (eye forward, 0.5) | `C_EYE_FORWARD` |
| c6–c9 | fog (R1 §5.3) | |
| c10, c11 | (0,0,0,0) | preprocess |
| c12 | (0, 0, **translucency**, 0) = `C_TRANSLUCENCY` | preprocess |
| c13–c20 | texture transform rows, maps 0–3 | C.1.4 step 6 |
| c15–c25 | model lighting (queued groups with a lighting block), uploaded by the group draw **before** the texture rows. The header gives both blocks the same registers (`TEXANIM_OFFSET 13`, 8 rows; `VERTEXLIGHT_OFFSET 15`, 11 rows), so c15–c20 end up holding the rows of maps 1–3. Only `transparent_generic_lit_m` reads lighting: its two point-light slots (c15–c20) therefore see texture rows (with identity rows the spot term `SPOT_B` is 0 and they add nothing); the distant lights and ambient (c21–c25) are intact. Object-only | R2 §2.8; `[read]` call order in 0x85F3B0 / 0x71C210; `[src]` `vsh/rasterizer_dx9_vsh_constants.h` |
| c29+ | node matrices | `_m` shaders |

Translucency `[read]` MCC 0x71CC50:

```
translucency = 1
if group.effect.type == 1 /*active camouflage*/: translucency = clamp(1 - group.effect.intensity, 0, 1)
if framebuffer_fade_source > 0 and group.animation and animation->values:
    translucency *= animation->values[framebuffer_fade_source - 1]
```

On structure it is always 1. c10–c12 are written only when the hs global `rasterizer_environment_fog` (MCC 0xC55154, default 1) is on and the sky case of C.1.7 does not apply.

What the vertex shaders output `[src]` `vsh/transparent_generic*.vsh` (P = world position, N = world normal; the `_m` versions skin both first):

| Output | Value |
|---|---|
| `T0` 2D | `(dot(uv01, c13), dot(uv01, c14))`, `w = 1`; `uv01 = (u, v, 0, 1)` |
| `T0` screenspace | `q = (clip.x, clip.y, clip.w, clip.w)`; `T0 = (dot(q, c13), dot(q, c14))`, `w = clip.w`. The pixel shader divides by w, so uv = transform of NDC xy |
| `T0` cube | `M·v`, rows of M = c13.xyz, c14.xyz and their cross product; `v` = reflection vector `2(E·N)N − E` (type 1), N (type 2) or E (type 3), with `E = eye − P` unnormalised |
| `T1..T3` | `(dot(uv01, c15/17/19), dot(uv01, c16/18/20))` |
| `D0.rgb` | 0, except `lit_m`: ambient + two point lights + two distant lights (c15–c25) |
| `D0.a` | `fog × translucency` ("fade none") |
| `D1.rgb` | `|N·F| × fog × translucency` (fade when parallel) |
| `D1.a` | `(1 − |N·F|) × fog × translucency` (fade when perpendicular) |

`F` = `C_EYE_FORWARD` (the camera axis, not the per-vertex eye vector). `fog` = `(1 − Af)(1 − Pf)`, identical in all eleven shaders:

```
x = dot(P, c7); y = dot(P, c8); z = dot(P, c6)
x = min(max(1-x, 0)^2, 1); y = min(max(1-y, 0)^2, 1); z = clamp(z, 0, 1)
x = min(x + y, 1)
x = (1-x)^2; y = (1-y)^2
Pf = (c9.y * (y - x) + x) * c9.z
Af = z * c9.x
fog = (1 - Af) * (1 - Pf)
```

So a generic surface is fogged by fading towards "nothing" for its blend mode (C.1.6, final stage), never by adding the fog colour. This answers R1 §13 #2 for the generic vertex shaders.

### C.1.6 The pixel shader: key, generated text, semantics

`[read]` MCC `transparent_generic_shader_get` 0x71BDF0, `transparent_generic_shader_key_build` 0x71B7B0, `transparent_generic_shader_compile` 0x71B120, `transparent_generic_shader_cache_add` 0x71B040; `[src]` `fx/transparent_generic_shader.psh`.

**Cache.** A data array ("shader transparent generic cache") of `{hash, ID3D11PixelShader*, 232-byte key}`. Lookup = hash of the key, then a 232-byte compare. On a miss the shader is compiled with `D3DCompileFromFile("shaders\fx\transparent_generic_shader.psh", macros, "main", "ps_5_0")` (or `D3DCompile` on an in-memory copy of the same text). `transparent_generic_shader_cache_build_all` 0x71C000 does this for every `sotr` tag up front. Nothing but the key selects the shader.

**Key (232 bytes, zero-filled first):**

| Byte | Content |
|---|---|
| 3 | 1 if `first map type != 0` → macro `FIRST_MAP_IS_CUBE` |
| 4 | `max(stage count, 1) + 1` = number of stages compiled, including the appended final stage |
| 5, 6, 7 | `framebuffer blend function`, `fade mode`, `fade source` (low bytes) |
| 8 + 28·s | stage `s`, 28 bytes (table below) |

Stage bytes (each the low byte of the tag word):

| Byte | Field | Byte | Field |
|---|---|---|---|
| 0 | flag `color mux` | 14 | colour output AB CD mux/sum |
| 1 | flag `alpha mux` | 15 | colour output mapping |
| 2–9 | colour A, A mapping, B, B mapping, C, C mapping, D, D mapping | 16–23 | alpha A, A mapping … D, D mapping |
| 10, 11 | colour output AB, AB function | 24, 25, 26 | alpha output AB, CD, AB CD mux/sum |
| 12, 13 | colour output CD, CD function | 27 | alpha output mapping |

- **No stages in the tag:** stage 0 is synthesised: colour A = map color 0 (5), B = one (1), output AB = scratch 0 (1); alpha A = map alpha 0 (5), B = one, output AB = scratch alpha 0. Result: `r0 = t0` (with `max(·, 0)` applied).
- **Appended final stage** `f = max(stage count, 1)`, from fade mode and blend function. Let `Fc`/`Fa` be the colour/alpha input numbers of the fade factor:

| Fade mode | `Fc` (colour input) | `Fa` (alpha input) | Value |
|---|---|---|---|
| 0 none | 19 `v0.aaa` | 9 `v0.a` | `D0.a` |
| 1 fade when perpendicular | 20 `v1.aaa` | 10 `v1.a` | `D1.a` |
| 2 fade when parallel | 10 `v1.rgb` | 20 `v1.b` | `D1.rgb` |

| Blend function | Final stage | Net effect (`F` = fade factor) |
|---|---|---|
| 0 alpha blend | alpha A = scratch alpha 0, B = `Fa`, alpha sum → scratch alpha 0 | `r0.a ×= F` |
| 1 multiply, 5 component min | colour A = scratch 0, B = `Fc`, C = one, D = `Fc` with mapping 1, sum → scratch 0 | `r0.rgb = r0.rgb·F + (1 − F)` |
| 2 double multiply | same with C = one half | `r0.rgb = r0.rgb·F + 0.5·(1 − F)` |
| 3 add, 4 subtract, 6 component max | colour A = scratch 0, B = `Fc`, sum → scratch 0 | `r0.rgb ×= F` |
| 7 alpha-multiply add | both the alpha part of 0 and the colour part of 3 | `r0 ×= F` |

  All unnamed bytes are 0 (inputs zero, mappings `clamp(x)`, outputs discard). Other fade modes or blend functions assert.

**Generated text.** One macro per stage, `S<n>_CONFIGURATION`, whose value is 30 comma-separated integers in the order of the `STAGE(...)` macro arguments `[read]` (push order at MCC 0x71B206–0x71B2A8):

```
n, key[2..9], key[0], key[10], key[11], key[12], key[13], key[14], key[15],
   key[16..23], key[1], key[24], key[25], key[26], key[27], (n == key4 - 1)
```

The last value is `is_fog_stage`: 1 only for the appended final stage. The `if (i == constant)` chains in the source fold at compile time.

**Semantics** `[src]` (this is what MCC executes; it is not bit-identical to the Xbox combiner, e.g. most input mappings do not clamp at 1):

```
t0 = FIRST_MAP_IS_CUBE ? texCUBE(map0, T0.xyz) : tex2D(map0, T0.xy / T0.w)
t1..t3 = tex2D(map_i, T_i.xy)
r0 = (0, 0, 0, t0.a);  r1 = 0;  v0 = D0;  v1 = D1

for each stage s (c0 = stage_color0[s], c1 = stage_color1[s]):
    A,B,C,D  = inmap(select_colour(input), mapping)           vec3
    AB       = (AB function == dot) ? vec3(dot(A, B)) : clamp(A*B, -1, 1)
    CD       = likewise with the CD function
    SUM      = colour_mux ? (r0.a >= 0.5 ? CD : AB) : AB + CD;   SUM = clamp(SUM, -1, 1)
    AB, CD, SUM = outmap(each, colour output mapping)
    a,b,c,d  = inmap(select_alpha(input), mapping)             scalars
    ab = clamp(a*b, -1, 1);  cd = clamp(c*d, -1, 1)             (alpha has no dot product)
    sum = alpha_mux ? (r0.a >= 0.5 ? cd : ab) : ab + cd;        sum = clamp(sum, -1, 1)
    ab, cd, sum = outmap(each, alpha output mapping)
    write colour outputs AB, CD, SUM; then alpha outputs ab, cd, sum
return r0                                                       (not clamped, no alpha test)
```

All inputs and the mux test read the register values from before the stage's writes.

| Value | Colour input | Alpha input |
|---|---|---|
| 0–4 | 0, 1, 0.5, −1, −0.5 | same |
| 5–8 | `t0.rgb` … `t3.rgb` | `t0.a` … `t3.a` |
| 9, 10 | `v0.rgb`, `v1.rgb` | `v0.a`, `v1.a` |
| 11, 12 | `r0.rgb`, `r1.rgb` | `r0.a`, `r1.a` |
| 13, 14 | `c0.rgb`, `c1.rgb` | `c0.a`, `c1.a` |
| 15–18 | `t0.aaa` … `t3.aaa` | `t0.b` … `t3.b` |
| 19, 20 | `v0.aaa`, `v1.aaa` | `v0.b`, `v1.b` |
| 21, 22 | `r0.aaa`, `r1.aaa` | `r0.b`, `r1.b` |
| 23, 24 | `c0.aaa`, `c1.aaa` | `c0.b`, `c1.b` |

| Value | Input mapping `inmap(x)` | Output mapping `outmap(x)` | Output register |
|---|---|---|---|
| 0 | `max(x, 0)` | `x` | discard |
| 1 | `1 − clamp(x, 0, 1)` | `x / 2` | `r0` (the final colour / alpha) |
| 2 | `2·max(x, 0) − 1` | `2x` | `r1` |
| 3 | `1 − 2·max(x, 0)` | `4x` | `v0` |
| 4 | `max(x, 0) − 0.5` | `x − 0.5` | `v1` |
| 5 | `0.5 − max(x, 0)` | `2(x − 0.5)` | `t0` |
| 6 | `x` | | `t1` |
| 7 | `−x` | | `t2` (8: `t3`) |

**The final stage at run time.** `fog_config` (c16): `x` = 1 when `rasterizer_environment_fog` is on (default), `y` = 1 only in the sky case below.
- `x > 0.5, y < 0.5` (always, for structure): the appended stage runs as an ordinary stage.
- `x > 0.5, y > 0.5`: instead `r0.rgb = clamp((1 − sat(c0.a))·max(r0.rgb, 0) + max(c0.a, 0)·max(c0.rgb, 0), −1, 1)`, a lerp to the planar fog colour.
- `x ≤ 0.5`: the stage is skipped.

`transparent_generic_stage_validate` MCC 0x71CB00 only logs errors (two outputs to the same register, dot product with sum or mux, alpha output to vertex alpha 0 = "fog density register"); the draw goes ahead regardless.

### C.1.7 Pixel constants

`[read]` MCC `transparent_generic_preprocess` 0x71CC50. One upload of 17 registers:

| Register | Value |
|---|---|
| c0 + s | `stage_color0[s]` = (r, g, b, a) |
| c8 + s | `stage_color1[s]` = `color1` (r, g, b, a) |
| c16 | `fog_config` = (x, y, ·, ·) |

```
k = (group.animation and stage.flags & 4 /*A-out controls color0 animation*/)
      ? animation->values[0]
      : periodic_function_evaluate(color0_animation_function, game_time_sec / color0_animation_period)
color0 = lower_bound + (upper_bound - lower_bound) * k            all four channels
if color0_source in 1..4 and group.animation and animation->colors:
    color0.rgb *= animation->colors[color0_source - 1]            (alpha untouched)
```

- No phase term; debug asserts require each colour channel in [0, 1].
- On structure there is no animation: `k` is always the periodic function of time and no source colour applies.
- **Sky case.** Only when geometry flag bit 4 is set **and** the blend function is 0 (alpha blend): `stage_color0[f]` = (planar fog colour, `clamp(−(N·eye − d)/planar_maximum_depth, 0, 1) × planar_maximum_density`) from `global_window_parameters.fog` (`plane` @32, `planar_color` @48, `planar_maximum_density` @60, `planar_maximum_depth` @68), `fog_config.y = 1`, and c10–c12 are not written. Bit 4 is part of the 0x1F that `render_model` sets for the sky (R1 §4.3) and is never set for structure. So an alpha-blended generic sky part is tinted towards the planar fog colour by the camera's depth under the fog plane, with no fade; every other sky blend mode takes the normal path.

### C.1.8 Framebuffer blend states

`[read]` MCC `rasterizer_set_framebuffer_blend_function` 0x840350 (HCEX 0x8369C358), tables MCC 0xB32168 / 0xB3218C / 0xB321B0:

| Function | `SRCBLEND` | `DESTBLEND` | `BLENDOP` | Result |
|---|---|---|---|---|
| 0 alpha blend | 5 SRCALPHA | 6 INVSRCALPHA | 1 ADD | `s·sa + d·(1 − sa)` |
| 1 multiply | 9 DESTCOLOR | 1 ZERO | 1 | `s·d` |
| 2 double multiply | 9 DESTCOLOR | 3 SRCCOLOR | 1 | `2·s·d` |
| 3 add | 2 ONE | 2 ONE | 1 | `s + d` |
| 4 subtract | 2 | 2 | 3 REVSUBTRACT | `d − s` |
| 5 component min | 2 | 2 | 4 MIN | `min(s, d)` |
| 6 component max | 2 | 2 | 5 MAX | `max(s, d)` |
| 7 alpha-multiply add | 2 ONE | 6 INVSRCALPHA | 1 | `s + d·(1 − sa)` |

MCC has no "min/max is broken" fallback (HCEX has one).

### C.1.9 Set but without effect in MCC

| Item | Why | Evidence |
|---|---|---|
| `alpha-tested` | Render states 15, 24, 25, 28 and 137 all write one sink dword (MCC 0x54AF4A0) that nothing reads. The cached state is read back in four places only, all for state 15/24: `_rasterizer_environment_lightmap_draw`, two model draws (0x8520A0, 0x852CA0) and `set_decal_shader` 0x85B750. The generic template has no `clip` or `discard` | `[read]` table at MCC 0xC3F888, callers of `rasterizer_dx9_get_render_state` 0x717AD0; `[src]` grep of `fx/transparent_generic_shader.psh` and `fx/chicago_shader.psh` (no match in either) |
| `mipmap bias` | Logged as unsupported, never used | `[read]` 0x71CC50 |
| Material lighting block on structure | Loaded into c15–c25 for queued groups, but only `transparent_generic_lit_m` reads those and it cannot be selected for an environment vertex type | `[read]` 0x85F3B0, table 0xAE7D48; `[src]` |
| `fx/transparent_generic.psh` (effect 110, vertex shader 23) | Samples texture 0 and returns it. No draw code asks for effect 110: all 60 call sites of `rasterizer_dx9_shader_effect_get` 0x85B000 were listed (constant arguments never 110; the variable ones cover 0–3, 5–31, 32–34, 38–39, 42–43, 78–101, 126–137 and HUD/detail-object indices), and no instruction in 0x710000–0x720000 or 0x830000–0x870000 has the immediate 0x6E | `[read]` |
| `lens flare`, `lens flare spacing` | Not read by the draw | `[read]` |

### C.1.10 Objects against structure; generic against chicago

On an object the same function runs with:

| Input | Object | Structure |
|---|---|---|
| Vertex shader | `_m` versions (type 4), node matrices in c29+ | non-`_m` (type 0 or 12) |
| `transparent lit` | `transparent_generic_lit_m`, `D0.rgb` = vertex lighting from the object's `render_lighting` | asserts |
| A–D function values and colours | From the object (`color0 source`, `A-out controls color0 animation`, texture animation sources, `fade source`) | None: sources read as 1, colours unmodified |
| `model_base_map_scale` | The model's base map u/v scale multiplies every map scale (not a screenspace first map) | (1, 1) |
| Bitmap index | The part's shader permutation; numeric counter | The material's `shader permutation` |
| Active camouflage | `translucency = 1 − effect intensity` | — |
| Sky | Flags 0x1F: drawn at once, no depth test, planar-fog final stage for alpha blend | — |
| Kit use `[tag]` (the 159 `sotr` tags no structure references) | `color0 source` on 31 stages, animation sources on 70 channels, 3 `transparent lit`; no `numeric`, no `fade source`, no cube first map with `first map is in screenspace` | None of these on the 160 structure ones |

Shared with `rasterizer_dx9_transparent_chicago_draw` MCC 0x85DF50 `[read]`: extra layers first; the permutation function and an identical vertex-shader table; cull, colour-write, blend-enable and (ineffective) alpha-test states; `rasterizer_set_framebuffer_blend_function`; the numeric counter; the sampler rules; `shader_texture_animation_evaluate` into c13–c20; c10–c12 with the same translucency rule (chicago skips the camouflage factor when its extra flag bit 0 is set); the sky planar-fog case. `fx/chicago_shader.psh` ends with the same per-blend fade formulas as the generic final stage `[src]`. Chicago differs in having per-map colour/alpha functions driven by constants (`shader_transparent_chicago_create`) instead of generated stages.

### C.1.11 Kit survey: generic shaders referenced by structure `[tag]`

160 distinct shaders on 3,040 materials (script `survey_sotr.py`; all 319 kit `sotr` tags in `survey_sotr_all.py`). Counts are shaders / materials.

| Feature | Values |
|---|---|
| Maps | 1: 152 / 2898; 2: 2 / 63; 3: 1 / 10; 4: 5 / 69 |
| Stages | 0: 128 / 2561; 1: 27 / 381; 2: 3 / 71; 7: 2 / 27 |
| `first map type` | 2D: 158 / 2977; reflection cube: 2 / 63 (`levels\a10\shaders\cryo glass`, `monitor glass`) |
| Blend function | add: 157 / 2975; alpha-multiply add: 1 / 59; alpha blend: 2 / 6 |
| Fade mode | none: 158 / 3012; parallel: 1 / 25 (`teleporter_shield`); perpendicular: 1 / 3 |
| Fade source, numeric, `transparent lit`, map flags, mipmap bias | none |
| Flags | none: 51 / 2155; `decal`: 100 / 778; `two-sided`: 5 / 101; `decal` + `two-sided`: 2 / 2; `draw before water`: 2 / 4 |
| Extra layers | 1 shader / 59 materials (`cryo glass` → `cryo glass tint`, also `sotr`) |
| Texture animation | u: `slide` on 12 maps; v: `slide` on 13; rotation: `zero` on 2; `map rotation` ≠ 0 on 7; no sources |
| Stage features | `color mux` 4 stages, `alpha mux` 4; `color0` animated on 4 stages (cosine 2, slide 2); no dot product; colour output mapping always identity; alpha output mapping ×4 on 2 stages; input mappings 0, 1, 2, 5 only; outputs only discard, scratch 0, scratch 1, map color 0 |

The common case (128 shaders, 84% of materials): one 2D map, no stages, additive, no fade. Output = `map.rgb × D0.a`, added to the frame; `D0.a` is the vertex fog factor. The next most common (24 shaders): one stage `map color 0 × constant color 1 → scratch 0`, a tint.

### C.1.12 Checklist for an implementer

1. Apply the C.1.2 defaults when loading.
2. Draw decal-flagged ones in pass 14 in material order with a depth bias towards the camera; queue the rest.
3. Depth test on, depth write off, colour write RGB, cull none if `two-sided`, blend from C.1.8. Ignore `alpha-tested`.
4. Draw `extra layers` first.
5. Vertex shader by C.1.5; constants c10–c12 = (0), (0), (0,0,1,0); c13–c20 from C.1.4 step 6 with the frame time.
6. Compile `fx/transparent_generic_shader.psh` with `FIRST_MAP_IS_CUBE` and the `S<n>_CONFIGURATION` macros of C.1.6 (tag stages, or the synthesised stage 0, plus the final stage); cache by the 232-byte key.
7. Pixel constants by C.1.7 with `fog_config = (1, 0)`.
8. Bind missing maps as opaque black.

---

## C.2 Specular lightmap and reflection passes on `shader_environment`

### C.2.1 Common

All four passes redraw opaque environment materials after the diffuse-texture pass, with depth `ZFUNC` 3 (EQUAL), no depth write, cull CCW, fog off. Order: specular lightmaps (pass 12), then reflection lightmap masks, mirrors, reflections (pass 13).

`shader_environment` fields read `[tag]` (HCEX types `shader_environment_specular_properties` @596, `shader_environment_reflection_properties` @680):

| Offset | Field |
|---|---|
| 40 | `flags`: bit 1 `bump map is specular mask` |
| 296 (+308 index) | `bump map` |
| 312, 316 | run-time bump scale u, v (= `bump map scale`, R1 §11) |
| 636 | specular `flags`: 0 `overbright`, 1 `extra-shiny`, 2 `lightmap is specular` |
| 656 | specular `brightness` |
| 680, 692 | `perpendicular color`, `parallel color` (rgb). **These specular colours are also the reflection tint** |
| 720 | reflection `flags`: 0 `dynamic mirror` |
| 722 | reflection `type`: 0 bumped cube-map, 1 flat cube-map, 2 bumped radiosity |
| 724 | `lightmap brightness scale` |
| 756, 760 | `perpendicular brightness`, `parallel brightness` (clamped to [0, 1] at load, MCC `shader_environment_postprocess` 0x874AD0; no other default touches the fields above) |
| 804 (+816 index) | `reflection cube map` |

Vertex constants, all four passes (set by each draw function): c10 = (bump scale u, bump scale v, ·, ·); c11 = (1, 0, 0, `u`); c12 = (0, 1, 0, `v`), with (`u`, `v`) from `shader_environment_get_base_map_animation` (R1 §2.5). c10.zw is (1, 1) in the specular-lightmap and mask passes and, in the mirror and reflection passes, the two 16-bit halves of a run-time global (MCC 0xC550E0) as floats; none of these vertex shaders reads c10.zw `[src]`. Bump uv = `(base uv + (u, v)) × bump scale`.

Destination alpha going in: the lightmap pass writes `A_lm` (bump-map alpha; 1 when the default vector texture is bound), the diffuse-texture pass multiplies it by its alpha `A_tex` (R1 §2.6). None of the four passes writes RGB and alpha together: the mask pass writes alpha only, the others RGB only.

Enabling globals (hs names from the table at MCC 0xC0F9AC; all default on): `rasterizer_mode` 0xC5513C must be 0 for every pass; `rasterizer_lightmap_mode` 0xC55128; `rasterizer_environment_specular_lightmaps` 0xC5514F; `rasterizer_environment_reflection_lightmap_mask` 0xC55150; `rasterizer_environment_reflection_mirrors` 0xC55151; `rasterizer_environment_reflections` 0xC55152; `rasterizer_bump_mapping` 0xC55161 (off: every "vector" texture request gets the default).

### C.2.2 Specular lightmap: present, and inert in MCC

`[read]` MCC `_rasterizer_environment_specular_lightmaps_begin` 0x84E2B0, `_rasterizer_environment_specular_lightmap_begin` 0x84DE90, `_rasterizer_environment_specular_lightmap_draw` 0x84DF00; HCEX 0x837A5D08.

| Item | Value |
|---|---|
| Runs when | `rasterizer_environment_specular_lightmaps`, lightmap mode 0, the lightmap has a texture; material: `brightness` > 0 and specular flags bit 2 |
| State | colour write RGB; blend on, `SRCBLEND` 7 DESTALPHA, `DESTBLEND` 2 ONE; alpha test on, ref 0 |
| Effect | 43 `env_spec_lm_bumped`; 42 `env_spec_lm_flat` with `bump map is specular mask` |
| Vertex shader, declaration | 22 `environment_specular_lightmap`; declaration 2 (lightmap stream) |
| Texture 0 | bump map (2D, usage 3); wrap, linear |
| Texture 1 | the lightmap bitmap; clamp, linear |
| Textures 2, 3 | `vector normalization` cube; clamp, linear |

Pixel constants as the code builds them (the answer to "which order"):

| Register | `cbuffer` name `[src]` | Built value |
|---|---|---|
| c0 | `c_specular_brightness` | `brightness` in all four components |
| c1 | `c_view_perpendicular_color` | (`perpendicular color`, 1) |
| c2 | `c_view_parallel_color` | (`parallel color`, 1) |
| c3 | `c_multiplier` | 4 with `overbright`, else 2, in all four components |

**Then, in MCC only:** `csmemset(block, 0, 64)` zeroes all four vectors, and `rasterizer_dx11_set_pixel_shader_constants(0, block, 3)` uploads c0–c2 = 0. The disassembly is straight-line, no branch: stores at 0x84E0DF–0x84E167, `call csmemset` 0x84E16C with arguments (`&block`, 0, 0x40), upload at 0x84E17A. `csmemset` MCC 0x5083E0 is a checked wrapper that tail-jumps to `memset`. c3 is never uploaded by either build (count 3), so in MCC it holds whatever the previous pass left in register 3.

Effect `[src]` `fx/env_spec_lm_bumped.psh`: every term of the result is multiplied by `c_specular_brightness.a`, so `res = 0`, and the shader ends with `clip(res.a − 0.001)`. **Every pixel of the pass is discarded.** HCEX builds the same four vectors and uploads c0–c2 without the memset (0x837A5D08), so the pass is live on Xbox 360; HCEX's own pixel shader is not in the kit.

For reference only (what the MCC source would compute with live constants) `[src]`:

```
N = 2*bump.rgb - 1  (bumped)   or (0,0,1) with mask = bump.rgb  (flat)
E = 2*cube(eye in tangent space) - 1;   L = 2*cube(incident radiosity in tangent space) - 1
R = 2*dot(N,E)*N - E;   s = saturate(dot(R, L));   lb = dot(lightmap.rgb, 0.5)
shadow = saturate(4*L.z) * saturate(4*E.z)
rgb = mix(parallel, perpendicular, saturate(dot(N,E))) * lb * multiplier * shadow * brightness * s^8 * 0.5
a   = lb * (mask.r + mask.g + mask.b) * brightness * multiplier * s^4 * 3        (mask = 1 when bumped)
```

A previewer matching MCC omits the pass.

### C.2.3 Reflection lightmap mask

`[read]` MCC `_rasterizer_environment_reflection_lightmap_masks_begin` 0x84CC20, `…_mask_begin` 0x84C8D0, `…_mask_draw` 0x84C950; `[src]` `fx/env_reflection_lm_mask.psh`, `vsh/environment_reflection_lightmap_mask.vsh`.

| Item | Value |
|---|---|
| Runs when | `rasterizer_environment_reflection_lightmap_mask` and `rasterizer_environment_reflections`, lightmap mode 0, the lightmap has a texture; material: (`perpendicular brightness` > 0 or `parallel brightness` > 0) and `lightmap brightness scale` < 1 |
| State | `COLORWRITEENABLE` 8 (alpha only); blend on, `SRCBLEND` 7 DESTALPHA, `DESTBLEND` 1 ZERO; alpha test off |
| Effect, vertex shader, declaration | 36; 16; 2 |
| Texture 0 | the lightmap bitmap at the lightmap uv; clamp, linear |
| Pixel constant c0 | `lightmap brightness scale` in all four components (the source calls it `c1`; it is the first `cbuffer` member) |

```
lum    = saturate(dot(lightmap.rgb, (128, 176, 80)/255))
src.a  = lum + (1 - lum) * lightmap_brightness_scale
dest.a = dest.a * src.a
```

With scale 0 the reflection is weighted by lightmap brightness; with scale ≥ 1 the pass is skipped.

### C.2.4 Mirror reflection

`[read]` MCC `_rasterizer_environment_reflection_mirrors_begin` 0x84D160, `_rasterizer_environment_reflection_mirror_draw` 0x84CD60; `[src]` `fx/env_reflection_mirror_flat.psh`, `vsh/environment_reflection_mirror.vsh`.

| Item | Value |
|---|---|
| Runs when | `rasterizer_environment_reflection_mirrors`, the window has a mirror view (`has_mirror`, MCC 0x563229C) and the target is 1; material: reflection flags bit 0 and a brightness > 0 |
| State | RGB; blend DESTALPHA, ONE; alpha test off |
| Effect | 38 `env_reflection_mirror_flat`; 39 `…_flat_specular` with `bump map is specular mask`. 37 `…_bumped` is never selected. Vertex shader 17, declaration 0 |
| Texture 0 | bump map (2D, usage 3); wrap, linear |
| Textures 1, 2 | `vector normalization` cube; clamp, mag linear, min/mip point |
| Texture 3 | rasterizer target 2 (the mirror view); clamp, linear |
| c0 | (−camera forward, `w`), `w` = 1 when the shader has no bump map, else 0 |
| c1 | (`perpendicular color`, `perpendicular brightness`) |
| c2 | (`parallel color`, `parallel brightness`) |

Formula: C.2.5 "flat" with two changes: the colour is `tex3(T3.xy / T3.w)` where `T3 = (clip.x + clip.w, clip.y + clip.w, 2·clip.w, 2·clip.w)` (screen position in [0, 1], y not flipped), and the tangent-space eye vector is built from `+F` instead of `−F`. Kit `[tag]`: 3 structure shaders / 5 materials are dynamic mirrors.

### C.2.5 Reflection

`[read]` MCC `_rasterizer_environment_reflections_begin` 0x84C720, `_rasterizer_environment_reflection_draw` 0x84C240; HCEX 0x837A7F38 (same selection); `[src]` `fx/env_reflection_bumped.psh`, `env_reflection_flat.psh`, `env_reflection_flat_specular.psh`, `vsh/environment_reflection_bumped.vsh`, `environment_reflection_flat.vsh`.

| Item | Value |
|---|---|
| Runs when | `rasterizer_environment_reflections`; material: a brightness > 0 **and** `reflection cube map` referenced |
| State | RGB; blend on, DESTALPHA, ONE; alpha test off |
| Declaration | 0 |
| Texture 0 | bump map (2D, usage 3; default (0.5, 0.5, 1) when absent); wrap, linear |
| Textures 1, 2 | `vector normalization` cube; clamp, mag linear, min/mip point |
| Texture 3 | `reflection cube map`, requested as a cube map, usage 0, bitmap = shader permutation % count; clamp, linear |
| c0, c1, c2 | as C.2.4 |

Effect selection (disassembly 0x84C356–0x84C3A9):

```
t = reflection type
if (t == 0 or t == 2) and (bump map is specular mask or no bump map): t = 1
t == 1 : effect 33 env_reflection_flat, or 34 env_reflection_flat_specular with "bump map is specular mask"   (vertex shader 15)
t == 0 or 2 : effect 32 env_reflection_bumped                                                                 (vertex shader 14)
```

- **Type 2 is type 0.** The only difference in the function: in a non-zero lightmap debug mode, type 2 binds the lightmap vertex buffer as stream 1. Effect 35 and vertex shader 18 `environment_reflection_radiosity` are unused.
- **A 2D bitmap in `reflection cube map`:** `rasterizer_set_texture` MCC 0x840EF0 compares the bitmap's type (word @10) with the requested type; on mismatch it logs "### ERROR incompatible bitmap type in shader" and binds `rasterizer data.default cube map` bitmap 0, which is black `[tag]`. The reflection is then zero. There is no 2D path. All 183 kit structure shaders that draw a reflection reference real cube maps `[tag]`.

Bumped `[src]`:

```
b   = 2*tex0(bump uv).rgb - 1
N   = normalize(T*b.x + B*b.y + Nv*b.z)                 world space, per pixel
E   = normalize(eye - P)                                per pixel
R   = normalize(2*dot(N,E)*N - E)
rc  = texCUBE(tex3, R).rgb
f   = dot(N,E)^2
att = mix(parallel_brightness, perpendicular_brightness, f)
tint= mix(parallel_color,      perpendicular_color,      f)
out = mix(rc^8, rc, tint) * att                         alpha 1
```

Flat `[src]`:

```
with a bump map (c0.w = 0):  E = normalised (-F) in tangent space (per vertex, renormalised by the cube);  N = 2*tex0.rgb - 1   (not normalised)
without        (c0.w = 1):  E = -F in world space (constant);  N = normalised vertex normal
R   = 2*dot(Ev, Nv)*Nv - Ev,  Ev = eye - P unnormalised, per vertex, interpolated
rc  = texCUBE(tex3, R).rgb;   f = dot(N,E)^2;   att, tint as above
out = mix(rc^8, rc, tint) * att * m        m = 1 (flat) or tex0.rgb (flat_specular)
```

- Fresnel form: the weight is `(N·E)²`, 1 facing the surface (perpendicular values), 0 at grazing (parallel values). Not clamped; no power other than 2.
- The tint is a lerp between the sharpened sample `rc⁸` (tint 0) and the plain sample (tint 1), per channel; brightness then scales it.
- In `flat_specular` with a bump map present, `N` is still decoded from texture 0, which is then the specular mask, not a normal. The code does that; 1 kit structure shader (8 materials) has the flag `[tag]`.

### C.2.6 One-pass equivalent (extends R1 §2.8)

From the blend states above `[inferred]`:

```
mask = A_lm * A_tex                                   (R1 §2.5, §2.6)
if lightmap texture present and (perp_b > 0 or par_b > 0) and lightmap_brightness_scale < 1:
    lum   = saturate(dot(lightmap.rgb, vec3(128, 176, 80)/255))
    mask *= lum + (1 - lum) * lightmap_brightness_scale
rgb  = L * T                                          lightmap pass × diffuse-texture pass
     + 0                                              specular lightmap: nothing in MCC (C.2.2)
     + mirror * mask                                  dynamic mirror shaders, only with a mirror view
     + refl * mask                                    C.2.5, when a brightness > 0 and a cube map is referenced
then fog (R1 §5.4)
```

`lightmap.rgb` is the raw lightmap texel at the lightmap uv. Dynamic-light specular (pass 12, `lights_render_specular`) also adds `× dest alpha` before the mask pass and is round 2's subject.

### C.2.7 Kit survey: `shader_environment` on structure `[tag]`

315 distinct shaders on 11,538 materials (script `survey_senv.py`); shaders / materials.

| Feature | Count |
|---|---|
| Reflection drawn (a brightness > 0 and a cube map) | 183 / 10,241 (89% of materials) |
| Brightness > 0 but no cube map (no reflection) | 2 / 9 |
| Reflection `type` in the tag | 0: 181; 1: 2; 2: none |
| Effective path | bumped: 160 / 9,495; flat: 23 / 746 (no bump map) |
| Mask pass applies (`lightmap brightness scale` < 1) | 181 / 10,237; scale 0 on 127 / 7,562, 0.125 on 8 / 1,094, 0.25 on 36 / 854 |
| Most used brightness pairs (perpendicular, parallel) | (0.35, 0.25): 4,949 materials; (0.45, 0.35): 1,560; (0.65, 0.45): 939 |
| Cube map bitmap type | cube map on all 183 |
| Dynamic mirror | 3 / 5 |
| Specular lightmap condition met (inert in MCC) | 12 / 465 |
| `bump map is specular mask` | 1 / 8 |

Reflections are on nearly every opaque surface, masked by lightmap brightness; they are the largest missing term in R1 §2.8.

### C.2.8 Other R1 §13 items closed here

- **#15, fake-light constants.** `[read]` MCC `_rasterizer_environment_lightmap_draw` 0x84BA1B–0x84BA61: only when `rasterizer_lightmap_mode == 1`, four registers from c13: c13 `C_FAKE_LIGHT0_DIRECTION` = (0.5, 0.6, 0.6, intensity 1.0); c14 `C_FAKE_LIGHT1_DIRECTION` = (0, 0, 1, intensity 0.1); c15 `C_FAKE_LIGHT_COLOR` = (0.9, 0.9, 0.8, 0); c16 `C_FAKE_LIGHT_AMBIENT` = (0.1, 0.1, 0.3, 0) (data MCC 0xB34380, 0xB34370, 0xB34360, 0xB34350 in that order).
- **#18, HCEX lightmap draw against MCC.** `[read]` HCEX `_rasterizer_environment_lightmap_draw_pp` 0x8378F010, compared with R1 §2.5's reading of MCC 0x84B7E0. Same: effect index `(no lightmap) + 2·(no self-illumination map)`; declaration 2, vertex shader 13; texture 0 bump map (none with `bump map is specular mask`), 1 self-illumination map with point filtering under `unfiltered`, 2 lightmap, 3 vector normalization; stream 1 = rendered vertices when there is no lightmap; c10 = (bump scale u, v, self-illumination `map scale`, 1) and the base-map rows; material colour; and, for variant 0 only, the plasma value (p, p, p, 0.5 − p), the primary and secondary colours as lerp(off, on, function), plasma on and off colours, with function input `(phase + time)/period`. HCEX only: real device alpha test (`AlphaTestEnable` = `alpha-tested` and a debug toggle) and a white hardware texture when the lightmap is null. MCC only: `c_alpha_ref`, `c_bump_attenuation_blending_v2`, `c_lightmap_incident_radiosity_enabled`, `c_debug_lightmap_ambient`, and the fake-light constants above.

---

## C — Closed from the R1/R2 open-question lists

| Item | Result |
|---|---|
| R1 §13 #5 | Order is c0 brightness, c1 (perpendicular colour, 1), c2 (parallel colour, 1), c3 multiplier (never uploaded). MCC zeroes the block before the upload; the pass discards every pixel (C.2.2) |
| R1 §13 #15 | Values and registers (C.2.8) |
| R1 §13 #18 | Compared; differences listed (C.2.8) |
| R1 §13 #2, for the generic vertex shaders only | Fog and fade formula (C.1.5); the pixel side multiplies by it per blend mode (C.1.6) |
| R1 §8.3, generic row | Whole draw path (C.1) |
| R1 §11, "Shader type (pad @36) `[inferred]`" | `[read]` `shader_postprocess` 0x8743E0, table 0xB4527C (C.1.2) |
| R1 §2.5, meaning of the four default-texture indices `[inferred]` | Values `[tag]`: black, white, mid grey, (0.5, 0.5, 1) (C.1.4) |

Corrections to R1: §2.7 reflection type 2 → effect 32, not 35 (C.2.5); §2.7 "specular lightmap" contributes nothing in MCC (C.2.2); §8.1 "decal-flagged shaders get geometry flags 7" means they are drawn at submission, unsorted (C.1.3); R1's `rasterizer_set_texture` 0x840EF0 is HCEX's `rasterizer_set_texture_for_effect` (0x8369C818), and the 5-argument MCC 0x840AC0 (`rasterizer_set_texture_no_effect`) is HCEX's `rasterizer_set_texture` (0x8369C960).

## C — Still open

| Item | What was tried |
|---|---|
| Who calls `shader_postprocess` with a non-zero second argument (defaults skipped) | No code xref; it is reached through the tag-group table. Run-time application is inferred from the kit's zero scales |
| Geometry flag bits 0 and 2 (set together with "no queue" for decals) | Bit 2 is tested only in the effect-shader case of the group draw; bit 0's reader not looked for |
| How the D3D9 depth-bias values (5e-5, slope 0.05) become a D3D11 rasterizer state, and their sign under reversed depth | Only the two `set_render_state` calls were read |
| Cube first map with `first map is in screenspace` | Read in the draw (C.1.4 step 6); no kit tag uses it, so nothing to compare against |
| Release-build behaviour of a `transparent lit` generic shader on structure | The tag build asserts; no kit tag does it |
| Periodic function tables | `periodic_function_evaluate` named and its interpolation read (1024-entry byte tables, 25.6 entries per unit, wrap handling for the two slide functions); table contents not dumped |
| HCEX pixel shader of the specular lightmap pass | Not in the kit; only the MCC source formula is known, and MCC never feeds it live constants |
| Dynamic-light specular draw (MCC 0x84D510, `rasterizer_dx9_environment_specular_light.c`) | Seen only to confirm it has no memset; round 2's subject |
| Mirror target orientation | Constants and uv formula given (C.2.4); the mirror view render itself is R1 §9.2 |
| Whether the structure fog pass really shows over decal-flagged transparents | Inferred from pass order and depth states (C.1.3); no frame capture |

## C — Functions named this round (MCC database; saved by the coordinator)

| Name | MCC | HCEX | Kind |
|---|---|---|---|
| `shader_texture_animation_evaluate` | 0x875A00 | 0x837559A0 | HCEX name (same arguments, asserts, arithmetic) |
| `periodic_function_evaluate` | 0x7B3D10 | 0x837B6E40 | HCEX name (assert text, call position) |
| `rasterizer_draw_static_triangles_static_vertices` | 0x8464E0 | 0x83791A10 | HCEX name, by position in `rasterizer_transparent_geometry_group_draw_internal` |
| `rasterizer_draw_static_triangles_dynamic_vertices` | 0x846220 | 0x837918E0 | same |
| `rasterizer_draw_dynamic_triangles_static_vertices2` | 0x845740 | 0x837917A8 | same |
| `rasterizer_draw_dynamic_triangles_static_vertices` | 0x8459B0 | 0x837916C0 | same |
| `rasterizer_draw_dynamic_vertices` | 0x845BD0 | 0x83791B90 | same |
| `rasterizer_draw_dynamic_triangles_dynamic_vertices` | 0x845450 | 0x837915E0 | same |
| `csmemset` | 0x5083E0 | not found by name | Bungie's cseries name, from the assert `size<=MAXIMUM_MEMSET_SIZE` in `cseries.c` |
| `shader_group_tag_to_type` | 0x875DA0 | — | descriptive |
| `shader_transparent_ignores_effect` | 0x8756B0 | — | descriptive (generic/chicago flag bit 5) |
| `transparent_generic_stage_validate` | 0x71CB00 | — | descriptive |
| `transparent_generic_shader_cache_build_all` | 0x71C000 | — | descriptive |
| `transparent_generic_shader_cache_initialize` | 0x71BFA0 | — | descriptive |

Functions used above that other researchers named during this round (not counted): `rasterizer_transparent_geometry_group_draw_internal` 0x860AD0, `rasterizer_transparent_geometry_get_primary_vertex_type` 0x83DE80, `rasterizer_set_framebuffer_blend_function` 0x840350, `rasterizer_set_texture_no_effect` 0x840AC0, `_rasterizer_model_transparent_geometry_submit` 0x851A70, `shader_postprocess` 0x8743E0, `rasterizer_dx9_set_transparent_decal_zbias` 0x83FC00, `set_decal_shader` 0x85B750, `rasterizer_dx11_effect_set_pixel_constant` 0x859DD0.

---

# D. Weather; placement difficulty bits; Euler angles; gbxmodel at load; mirrors

Round 3, researcher D. Tags as in R1/R2: `[read]` (function + address; `MCC` = `haloce_mcc_tag_test.exe`, `HCEX` = `HCEX_Release.xex`), `[tag]`, `[src]`, `[inferred]`. Tag offsets are decimal. Decompiles and survey scripts: `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/D/{mcc,hcex,py}`.

Three pieces of code read here are **not functions in the MCC database** (IDA did not define them, and this round may not): `wind_update` at 0x873E30 (inside the range IDA gives `wind_initialize_for_new_map` 0x873DE0; reached through the thunk 0x8707D0), the `point_physics` block postprocess at 0x825DF0, and the `gbxmodel` group postprocess at 0x7D9E60–0x7DB5DA. They were read as disassembly.

---

## D.1 Weather particle systems (item 6)

MCC and HCEX agree line for line in every function below (same constants, same order of random draws); the only MCC difference found is one extra gate (D.1.2). HCEX gives the names and types.

### D.1.1 Tags

**`weather_particle_system`** (`rain`, 48 bytes): `flags` @0 (no reader found), `particle types` block @36 (604-byte elements, at most 8 used at run time: the datum has 8 type slots).

Particle type element `[tag]` definitions, `[read]` HCEX type `weather_particle_type_definition`:

| Off | Field (HCEX name) | Use |
|---|---|---|
| 0 | `name` | none |
| 32 | `flags`: bit 0 `interpolate colors in hsv`, bit 1 `… along long hue path`, bit 2 `random rotation` | colour pick; initial rotation |
| 36, 40 | `fade-in start / end distance` (`distance_fadein_*`) | alpha by view depth (D.1.7) |
| 44, 48 | `fade-out start / end distance` | alpha by view depth; **+48 is also the box width** |
| 52, 56 | `fade-in start / end height` | scales the particle **count** by camera z (D.1.4) |
| 60, 64 | `fade-out start / end height` | same |
| 164, 168 | `particle count` bounds (particles per cubic world unit) | density, one random pick per system creation |
| 172 | `physics` (`point_physics` ref; tag index @184) | D.1.5 |
| 204, 208 | `acceleration magnitude` bounds | random-walk acceleration |
| 212 | `acceleration turning rate` (fraction) | |
| 216 | `acceleration change rate` | |
| 252, 256 | `particle radius` bounds (world units) | sprite size |
| 260, 264 | `animation rate` bounds (frames per second) | sprite index advance |
| 268, 272 | `rotation rate` bounds (**radians** per second in the file) | sprite rotation |
| 308, 324 | `color lower / upper bound` (real ARGB: a @+0, rgb @+4) | per-particle colour |
| 340 | pad → **run-time `runtime_oo_width`** | sprite scale (below) |
| 404 | `sprite bitmap` (tag index @416) | |
| 420 | `render mode` {0 screen facing, 1 parallel to direction, 2 perpendicular to direction} | sprite basis |
| 422 | `render direction source` {0 from velocity, 1 from acceleration} | |
| 424 | embedded `shader_effect` (180 bytes); pad @424..463 is the `_shader` base, **type word @460 set to 1 at load** | |
| 464 | `shader flags`: bit 0 `sort bias`, bit 1 `nonlinear tint`, bit 2 `don't overdraw fp weapon` | D.1.9 |
| 466 | `framebuffer blend function` {0 alpha blend, 1 multiply, 2 double multiply, 3 add, 4 subtract, 5 component min, 6 component max, 7 alpha-multiply add} | D.1.9 |
| 468 | `framebuffer fade mode` {0 none, 1 fade when perpendicular, 2 fade when parallel} | D.1.8 |
| 470 | `map flags`: bit 0 `unfiltered` | sampler 0 |
| 500 | secondary `bitmap` (tag index @512) | multitexture path |
| 516 | `anchor` {0 with primary, 1 with screen space, 2 zsprite} | |
| 518 | secondary map `flags`: bit 0 `unfiltered` | sampler 1 |
| 520–575 | u-, v-, rotation-animation of the secondary map (source, function, period, phase, scale; centre @568) | texture-1 transform |
| 580 | `zsprite radius scale` | zsprite path |

Load-time fix-ups `[read]` MCC `weather_particle_system_postprocess` 0x52FA50 (group postprocess; runs because the game loads with flag 0, D.4):
- +36 = max(+36, 0); +40 = max(+40, +36); +44 = max(+44, +40); +48 = max(+48, +44); **+48 == 0 → 1.0**.
- If all four heights (+52, +56, +60, +64) are 0: +52 = +56 = −FLT_MAX, +60 = +64 = +FLT_MAX (so the height factor is 1).
- Word @460 = 1 (`_shader_type_effect`).
- **+340 = 1 / M**, M = max over every sprite of every sequence of the sprite bitmap of `max((right − left) × bitmap.width, (bottom − top) × bitmap.height)` (sequence element 64 bytes: sprites block @52; sprite element 32 bytes: bitmap index @0, left @8, right @12, top @16, bottom @20, registration point @24; bitmap data element 48 bytes: width @4, height @6). M == 0 → 1.0.

**`point_physics`** (`pphy`, 64 bytes) `[tag]`: `flags` @0 {0 flamethrower particle collision, 1 collides with structures, 2 collides with water surface, 3 uses simple wind, 4 uses damped wind, 5 no gravity}, `density` @32 (g/mL), `air friction` @36, `water friction` @40, `surface friction` @44, `elasticity` @48. Load-time `[read]` MCC block postprocess 0x825DF0 (disassembly):
- `air friction` ×= 10000; `water friction` ×= 10000;
- pad +4 (`runtime_mass_over_radius_cubed`) = density × 0.001 × 4.1887903 × 28316846 = density × 118613.34;
- pad +8 (`runtime_water_buoyancy_scale`) = 1 − 2·density / (density + 1.0);
- pad +12 (`runtime_air_buoyancy_scale`) = 1 − 2·density / (density + 0.0011).

Globals `[read]` MCC `point_physics_initialize_for_new_map` 0x8260F0: medium mass per r³: air = 0.0011 × 118613.34 = 130.47, water = 118613.34. Gravity `[read]` MCC 0x8222E0: 0.0035651791 per tick² (×900 = 3.2087 wu/s²).

**`wind`** (64 bytes) `[tag]`, HCEX `wind_definition`: `velocity` bounds @0/@4, `variation area` (yaw @8, pitch @12, radians), `local variation weight` @16, `local variation rate` @20, `damping` @24. No postprocess (group and block procs are null, MCC 0xC593D0/0xC59390).

**sbsp** `[read]` MCC offsets: `weather palette` @436 (240 bytes: `particle system` tag index @44, `wind` tag index @140, `wind direction` @144, `wind magnitude` @156; the two scale-function names @52/@164 and run-time indices @50/@162 are **not read** by any function below, and no kit entry fills them `[tag]`), `weather polyhedra` @448 (32 bytes: bounding sphere centre @0, radius @12, `planes` block @20 of 16-byte planes), `clusters` @308 (104 bytes: `fog` short @2, `weather` short @8), `fog planes` @376 (32), `fog regions` @388 (40: `fog palette` @36, `weather palette` @38), `fog palette` @400 (136: fog tag index @44).

### D.1.2 Which system, and the gates

`[read]` MCC `weather_particle_systems_render` 0x531430, HCEX 0x8373D838; MCC `scenario_location_underwater` 0x8719D0, HCEX 0x83704828; MCC `scenario_fog_region_index_from_location` 0x870B20 (descriptive name).

Gates: MCC byte 0xC53E12 ≠ 0 (shared with `particle_systems_render`; copied from a player-profile byte in `player_ui.c` 0x5D0AF0, the video "particles" option `[inferred]`; static default 2) **and** debug byte 0xC07498 (default 1; HCEX global `weather`) **and** the window has a local player (so the mirror view, drawn with local player −1, has no weather). HCEX has only the last two.

Palette index, each frame:
1. Fog region of the camera: `clusters[c].fog` (+2) = −1 → none; ≥ 0 → that region; high bit set → index (& 0x7FFF) into `fog planes`: the plane's region (short @0) if `dot(plane.n, camera) − plane.d + (fog is water ? fog tag +116 : 0) < 0`, else none.
2. With a region: `under_water` = the region's fog tag `flags` bit 0 (`is water`); index = `fog regions[r].weather palette`. If that is −1, or there is no region: index = `clusters[c].weather`.
3. Definition = `weather palette[index].particle system`. When it differs from the system's current definition: delete all its particles, then `weather_particle_system_new(definition, scale 1.0)`.

So R1 §9.4 holds for MCC, with one addition: a fog region with weather palette −1 falls back to the cluster's weather but keeps its underwater flag.

### D.1.3 Run-time data

`[read]` HCEX types; MCC layouts are identical (MCC systems at 0xF50DB4, 4 × 156 bytes, one per local player; active count word 0xF50DB0; particle pool 0xF50DA8 = `data_new("weather particles", 512, 84)`, MCC 0x5313C0).

| Type | Fields (offset) |
|---|---|
| `weather_particle_system_datum` (156) | `definition_index` 0, `time` 4, `time_delta_sec` 8, `scale` 12, `location` 16 (leaf, cluster), `weather_palette_index` 24, `under_water` 26, `types[8]` 28 |
| `weather_particle_type_datum` (16) | `density` 0, `box_width` 4, `particle_count` 8 (short), `first_particle_index` 12 |
| `weather_particle_datum` (84) | `position` 4 (**box-local**, each axis in [0, box_width)), `velocity` 16, `acceleration` 28, `sequence_index` 40 (short), `sprite_index` 44 (float), `rotation` 48, `color` 52 (a, r, g, b), `radius` 68, `rotation_rate` 72, `animation_rate` 76, `next_particle_index` 80 |
| `wind_state` (32, per palette entry) | `valid` 0, `velocity_variance` 4, `angular_variance` 8 (yaw), 12 (pitch), `velocity` 16, `velocity3d` 20 |

At system creation, per type `[read]` MCC 0x52FD30 (inlined in 0x531430), HCEX 0x8373C108: `density = random(particle count bounds)`, `box_width = fade-out end distance (+48)`, no particles.

Random numbers `[read]`: the local random seed, `seed = seed × 1664525 + 1013904223`; real in [0,1] = `(seed >> 16) / 65535`; `random_range(a, b)` = `a + (((b − a) × (seed >> 16)) >> 16)`.

### D.1.4 Count, creation, recycling

`[read]` MCC `weather_particle_system_update` 0x530F80, HCEX 0x8373CD20 + `weather_particle_system_update_particle_count` 0x8373C8E8. Called from the render function each frame; `dt = render.time_delta_since_frame_sec` (MCC 0x55970E8).

```
hin  = clamp((camera.z − fade_in_start_height) / (fade_in_end_height − fade_in_start_height), 0, 1)
hout = clamp((camera.z − fade_out_start_height) / (fade_out_end_height − fade_out_start_height), 0, 1)
target = max(0, (int)(density × box_width³ × system.scale × hin × (1 − hout) / active_system_count))
```
Particles are created until `particle_count == target` or the 512-datum pool is full, and deleted from the head of the list while above target. Nothing else ever deletes or respawns a particle: they live for ever and are **wrapped**, not recycled.

New particle `[read]` MCC `weather_particle_system_new_particle` 0x52FEA0, HCEX 0x8373C250; random draws in this order: position x, y, z = random(0, box_width) each; velocity = 0; acceleration = random unit vector × random(acceleration bounds); radius = random(+252, +256); animation rate = random(+260, +264); rotation rate = random(+268, +272); rotation = random(0, 2π) with flag bit 2, else 0; `sequence_index = random_range(0, sequences.count)`; `sprite_index = random(0, that sequence's sprite count)`; rgb = `rgb_colors_interpolate(lower.rgb, upper.rgb, random u, flags)`; alpha = random(lower.a, upper.a). Because positions are uniform in the box and motion is a translation plus a wrap, **the population is uniform in the box at all times**.

### D.1.5 Per-frame motion

Per particle, in list order `[read]` MCC 0x530F80, `weather_particle_update_physics` 0x5316F0 (HCEX 0x8373CA78), `point_physics_update` 0x826150 (HCEX 0x836E0788), `weather_particle_system_wrap_point` 0x531280 (HCEX 0x8373C548):

1. `sprite_index = fmod(sprite_index + animation_rate × dt, sprite count of its sequence)`; `rotation += ±rotation_rate × dt` (+ when the particle's datum index is even, − when odd).
2. If either acceleration bound is non-zero:
   ```
   m = |a|;  if m ≥ 0.0001: a /= m  else m = 0
   m = m + random(−change_rate, +change_rate);  if m < lower: m = lower  else m = min(m, upper)
   a = (a × (1 − turning_rate) + random_unit_vector × turning_rate) × m
   velocity += a × dt
   ```
3. `point_physics_update(flags = under_water ? 7 : 5, pphy, …, radius, dt)`; with these flags (bit 0 = use the system's palette index, bit 1 = in water, bit 2 = no collision):
   ```
   wind_flags = (pphy bit 3 ? 1 : 0) | (pphy bit 4 ? 2 : 0)
   current = wind current at the particle position (D.1.6)
   k = (in water ? water_friction : air_friction) × r²          (frictions already ×10000)
   b = in water ? water buoyancy scale : air buoyancy scale;  0 with pphy bit 5 (no gravity)
   M = (medium mass per r³ + pphy mass per r³) × r³
   velocity.z += 3.2087 × b × dt
   t = M ≠ 0 ? clamp(dt × k / M, 0, 1) : (k ≠ 0 ? 1 : 0)
   velocity += (current − velocity) × t
   position += velocity × dt
   ```
   With caller bit 2 set the collision flags reduce to 1, so `collision_test_vector` hits nothing and the end point is taken `[read]` flags, `[inferred]` that flag 1 alone tests nothing: **weather particles never collide**, whatever the `pphy` flags say (kit snow and rain have `collides with structures`).
4. `position += D × 0.001`, D = `seed_random_direction3d(seed = the particle's own datum index)`: a fixed direction per particle, a constant drift per frame.
5. Wrap each axis: `p = fmod(p, w) + (p < 0 ? w : 0)`.

Steady fall speed of a kit snow flake in still air (r = 0.25, density 0.03, air friction 0.8): b = −0.929, M = 3688.9 r³, k = 8000 r², so `v.z → −2.98 / (2.169 / r) ≈ −0.34 wu/s` `[inferred from the formulas]`.

### D.1.6 Wind

`wind_update`, once per game tick `[read]` MCC 0x873E30 (disassembly), HCEX 0x837C1A30. `wind_globals.time += 1`; per palette entry with a wind tag (else `valid = 0`):
```
velocity_variance = clamp(velocity_variance ± 0.01, 0, 1)      (+ when random_range(0,2) ≠ 0)
pitch_variance    = clamp(pitch_variance ± 0.01, −1, 1)
yaw_variance      = clamp(yaw_variance ± 0.01, −1, 1)
velocity = wind.velocity.lower + (upper − lower) × velocity_variance
(yaw, pitch) = euler_angles2d_from_vector3d(palette.wind_direction)          (D.3)
yaw   += wind.variation_area.yaw   × yaw_variance   × 0.5
pitch += wind.variation_area.pitch × pitch_variance × 0.5
velocity3d = vector3d_from_euler_angles2d(yaw, pitch) × palette.wind_magnitude × velocity
```
State starts zeroed at map load (`wind_initialize_for_new_map` MCC 0x873DE0, HCEX 0x837C1FD8), so the first wind is the lower velocity bound along the palette direction.

Current at a point `[read]` MCC `scenario_get_current_from_weather_palette` 0x873B80 (with `wind_variance_get` inlined), HCEX 0x837C2020 + 0x837C1E78:
```
w = (wind_flags & 1) ? 0 : wind.local_variation_weight
A = state.velocity × wind.local_variation_weight / 3
V = Σ over axes i = 0,1,2 of variance[i][ round(|position[i] + K[i] × wind.local_variation_rate × time| × 8) & 63 ],  K = (0.1, 0.2, 0.07)
current = state.velocity3d × (1 − w) + V × A;   if (wind_flags & 2): current ×= (1 − wind.damping)
```
`variance` is 3 × 64 vectors built at map load: entries 0, 8, …, 56 are random unit vectors (global random seed), the seven between are a uniform cubic spline through the four neighbouring control points (wrapping mod 8). Note `[read]`, against the tag's comment: `uses simple wind` does not remove the local variation term; it only stops the global wind being scaled by `1 − weight`.

`scenario_get_current` MCC 0x873A70 (objects and effects, not weather) picks the palette index from the fog region or cluster in the same way as D.1.2.

### D.1.7 Render: boxes, clipping, fades, polyhedra

`[read]` MCC `weather_particle_system_render` 0x530580, HCEX 0x8373CF90. Per type with particles (w = `box_width`):

1. **Polyhedra**: collect up to 8 `weather polyhedra` with `|centre − camera|² < (radius + w)²` (MCC logs "too many weather polyhedra visible." past 8).
2. **Clip planes**: the frustum's four side planes (`render.frustum.world_planes[0..3]`) plus `(camera.forward, dot(forward, camera + forward × w))`: a far plane at depth w. A point is inside when `dot(n, p) − d < 0` on all five. There is no near plane.
3. **Boxes**: origin O = `camera − wrap(camera)` per axis (= `floor(camera / w) × w`). Box 0 is at O. The 26 neighbours at O + (i, j, k) × w, i, j, k ∈ {−1, 0, 1}, in order x outer, y, z inner, are added when `render_frustum_cube_visible` accepts their cube (at most 26 boxes in all; MCC asserts).
4. `build_sprites_begin(data, type.particle_count, sprite bitmap, &type.shader_effect, 0)`.
5. Per particle: take the **first** box in which the box-local position passes all five planes; skip the particle if none. World position P = box origin + position. Then:
   ```
   depth = dot(P − camera, forward);  far = min(w, fade_out_end)
   draw only if depth > fade_in_start and depth < far
   fade = clamp((depth − fade_in_start)/(fade_in_end − fade_in_start), 0, 1)
        × (1 − clamp((depth − fade_out_start)/(far − fade_out_start), 0, 1))
   ```
   **Polyhedra exclusion**: skip the particle if for any collected polyhedron `dot(n, P) − d ≥ 0` on every plane (kit check: each polyhedron's sphere centre is on the positive side of all its planes `[tag]` b40_c).
   Direction = acceleration when `render direction source` = 1, else velocity; with `render mode` ≠ 0 and a zero direction, `global_up3d`.
   `build_sprite(data, render mode, sequence_index, (int)sprite_index, &P, &direction, rotation, size = 2 × radius × runtime_oo_width, &color, fade, 0)`.
6. `build_sprites_end(data)`.

### D.1.8 The sprite quad

`[read]` MCC `build_sprite` 0x832620 (`render_sprite.c`; shared with effect particles), helpers 0x833760 (transform), 0x832F20 (basis), 0x8331F0 (per-bitmap vertex batch, 16 at most).

- Skipped when: the sequence's `first bitmap index` (short @32) is −1, or the sprite index is outside the sequence. (Kit `snow flakes_alpha` has a second, empty sequence with first bitmap −1, so about half of c40's particles are never drawn `[tag]`.)
- Origin and direction are taken to **view space** (matrix at MCC 0x5597150). Basis (x axis, y axis) in view space:
  - mode 0 screen facing: (1,0,0), (0,1,0);
  - mode 1 parallel to direction: x = normalize(direction), y = normalize(origin × x) (a streak seen from the side);
  - mode 2 perpendicular: x = normalize(direction × R), R = view-space `global_up3d`, or the second reference vector (MCC `off_C47648`) when `dot(direction, up)² > 0.99 |direction|²`; y = x rotated −90° about the direction.
- Four corners n = 0..3 → (u, v) = (left, bottom), (right, bottom), (right, top), (left, top). With `rx = registration.x`, `ry = registration.y`:
  ```
  dx = u − (left + rx);   dy = (top + ry) − v
  (dx, dy) rotated by `rotation` (x' = dx cos − dy sin, y' = dy cos + dx sin)
  position = origin + (x_axis × x' + y_axis × y') × bitmap.width × size
  ```
  Both axes are scaled by the bitmap **width**. With `size` as above, the largest sprite of the bitmap spans 2 × radius world units.
- Vertex = 24 bytes: position (view space) 12, colour ARGB8 4, u, v. Colour rgb = the particle colour. Alpha byte = `(blend function == 0 or nonlinear tint) ? colour.a × 255 : 255`, times `fade × F`, where F applies only for `framebuffer fade mode` ≠ 0 and render mode ≠ 0: `c = |dot(origin, x × y)| / |origin|`; mode 1 → F = c, mode 2 → F = 1 − c.
- Per window at most 11 sprites whose screen coverage exceeds 0.5 are kept (counters reset in `build_sprite_prepare_for_window` 0x833370).

### D.1.9 The draw

**Weather does not rasterise at pass 17.** `build_sprites_end` MCC 0x833950 computes the centroid of the drawn sprites (back to world space) and, per bitmap batch, calls `_rasterizer_dynamic_unlit_geometry_draw` MCC 0x846980, which **queues a transparent geometry group**: shader = the type's `shader_effect`, vertex type 6, quad list (index-buffer code −4), 2 triangles per sprite, flags 0x20 (`_rasterizer_geometry_viewspace_bit`), `z_sort = −dot(centroid − camera, forward)`, +0.25 with shader flag `sort bias`. The group is drawn with all other transparent groups, back to front, in R1 pass 21 (`rasterizer_transparent_geometry_draw(0)`): an effect shader is neither water nor "draw before water".

Group draw, shader type 1 `[read]` MCC `rasterizer_transparent_geometry_group_draw` 0x85F3B0 (case 1):

| Item | Rule |
|---|---|
| Pixel effect | `multi` = secondary bitmap present and anchor ≠ 2. Base index: nonlinear tint ? (multi ? 78 : 90) : (multi ? 84 : 96). With anchor 2 + secondary bitmap (zsprites enabled, byte 0xC55198 = 1): 132, or 126 with nonlinear tint. Then + by blend function: 0 → +2, 1 or 5 → +4, 2 → +3, 3, 4 or 6 → +1, 7 → +5. Names (effect table 0xC553D0): 78 `eff_multitex_nlin_tint`, 84 `eff_multitex_normal_tint`, 90 `eff_nlin_tint`, 96 `eff_normal_tint`, each followed by `_add`, `_alpha_blend`, `_double_mul`, `_mul`, `_mul_add`; 126/132 the `_z` set |
| Vertex shader | from the effect entry: 5 `effect` (no secondary map), 6 `effect_multitexture` (7 `effect_multitexture_screenspace` when the shader's vertex permutation is 2), 8 `effect_zsprite` (declaration 16, extra stream) |
| Declaration | 6 |
| State | ZENABLE 1, ZWRITEENABLE 0, ZFUNC 7; CULLMODE 1 (none); COLORWRITEENABLE 7 (RGB); ALPHABLENDENABLE 1; ALPHATESTENABLE 0 |
| Blend (SRC, DEST, OP) by blend function | 0: 5 SRCALPHA, 6 INVSRCALPHA, ADD · 1: 9 DESTCOLOR, 1 ZERO, ADD · 2: 9 DESTCOLOR, 3 SRCCOLOR, ADD · 3: ONE, ONE, ADD · 4: ONE, ONE, 3 REVSUBTRACT · 5: ONE, ONE, 4 MIN · 6: ONE, ONE, 5 MAX · 7: ONE, 6 INVSRCALPHA, ADD (tables MCC 0xB32168, 0xB3218C, 0xB321B0) |
| Texture 0 | the sprite's bitmap; address WRAP (bits 1, 2 of `map flags`, absent from the tag definition, would clamp U, V); LINEAR for mag/min/mip, POINT with `unfiltered` |
| Texture 1 | secondary bitmap when present, same rules from @518 |
| Vertex constants | c13 = (1,0,0,0), c14 = (0,1,0,0); c15, c16 = texture-1 transform rows from the animation block @520 (zero without a secondary map); c26–c28 = view-to-world rows (camera basis vectors at MCC 0x563233C/0x5632348/0x5632354, translation = camera position) because of the view-space flag; identity otherwise. Fog constants c6–c9 as everywhere |

Shaders `[src]`: `vsh/effect.vsh`: world = c26..28 · position, then view-projection; `T0 = uv`; `D0.rgb = colour.rgb`; **`D0.a = colour.a × (1 − Af)(1 − Pf)`**, the same atmospheric/planar fog densities as other vertex shaders: sprites fade out in fog instead of taking its colour. `fx/eff_common.h`: `r0.rgb = t0.rgb × d0.rgb` (or `lerp(t0⁴, t0, d0.rgb)` with nonlinear tint), `r0.a = t0.a`; then alpha blend: `r0.a ×= d0.a`; multiply: `rgb = lerp(1, rgb, d0.a)`; double multiply: `lerp(0.5, rgb, d0.a)`; add: `rgb ×= d0.a`; alpha-multiply add: `r0 ×= d0.a`.

### D.1.10 Kit survey

`[tag]` 4 systems, 7 particle types; none has a secondary bitmap, nonlinear tint or zsprite, so only `effect.vsh` + `eff_normal_tint_alpha_blend` (98) and `eff_normal_tint_mul_add` (101) are used.

| System / type | Box w | Density | Count at full height factor | Radius | Mode | Blend, fade mode | Physics (flags; density; air friction) | Notes |
|---|---|---|---|---|---|---|---|---|
| `levels\b40\snow` / snow flakes | 4.5 | 4 | 364 | 0.2–0.3 | 0 | 0, none | `snow` (22; 0.03; 0.8) | flag `random rotation`; rotation rate 0.17–0.52 rad/s; animation −30..30; alpha 0.54–0.35; 1 sprite 128² |
| `levels\c40\c40_snow` / snow flakes | 4.5 | 8 | 729 → **512** (pool) | same | 0 | 0, none | `snow` | bitmap `snow flakes_alpha`: about half get the empty sequence and are not drawn |
| `levels\c10\swamp bugs and rain` / black beetle | 6 | 0.05–0.1 | 10–21 | 0.015–0.018 | 0 | **7**, none | `beetle` (0; 0.001065; 0.0005) | acceleration 3–3.5, turning 1 |
| … / canopy rain | 5 | 1.5–2 | 187–250 | 0.10–0.12 | **1** (velocity) | 0, **1** | `rain` (22; 0.16; 0.15) | hsv flag; alpha 0.54–0.35 |
| … / large insect | 6 | 0.02–0.05 | 4–10 | 0.03–0.04 | 0 | 0, 1 (no effect in mode 0) | `large insect` (0; 0.001; 0.0007) | acceleration 5–6, turning 1, change 0.25 |
| `levels\b30\water debris` / water debris | 1.5 | 30–40 | 101–135 | 0.02–0.045 | 1 | 0, none | `water debris` (0; 1.2; water friction 7) | 8 sprites |
| … / bubbles | 3 | 2 | 54 | 0.01–0.045 | 1 | 0, 1 | `steam` (16; 0.00085; water friction 1.5) | hsv flag |

All seven have heights −500, −499, 500, 600: the height factor is 1 anywhere a level is. Counts above share the 512 pool across the types of the active system (c10: at most 281).

Palette use `[tag]` (96 sbsps: 35 have a palette, 47 entries, 43 with a wind, **10 with a particle system**, 90 polyhedra in all):

| sbsp | Particle system | Reached through | Wind (direction, magnitude) | Polyhedra |
|---|---|---|---|---|
| b40_a, b40_b, b40_c | `levels\b40\snow` | cluster weather 0 on 30/65, 31/52, 7/17 clusters | `levels\b30\outside` (b40_c: `levels\a30\outside_a30`), (1,0,0), 1 | 11, 23, 10 (6–12 planes) |
| c40_a, c40_b, c40_c | `levels\c40\c40_snow` | 27/65, 33/56, 7/17 clusters | `levels\b30\outside`, (1,0,0), 1 | 11, 23, 10 |
| c10_exteriora, c10_exteriorb | `levels\c10\swamp bugs and rain` | 93/98, 41/46 clusters; their fog region selects entry 1 "nothingness" (weather off inside the fog volume) | `levels\b30\outside`, (0,0,0), **0** (only the local-variation term moves the air) | 1 each |
| b30a | `levels\b30\water debris` | only through its fog region (entry 2 "underwater") | `levels\b30\underwater` | 0 |
| b30b | `levels\b30\water debris` (entry 2) | no fog region and no cluster uses it: never shown | | 0 |

Kit `wind` tags `[tag]` (24): 20 identical (the 18 `levels\test\*\multiplayer`, `levels\a30\outside_a30`, `digsite\levels\ruinedpain\multiplayer`): velocity 0.6–1.0, variation area (50°, 20°), weight 0.5, rate 1.5, damping 0.7. `b30\outside` 1.0–1.5, (50°, 20°), 0.5, 1.0, 0.7. `b30\inside` 0.1–0.15, (180°, 20°), 0.8, 0.5, 0.7. `b30\underwater` 0.1–0.2, (0, 0), 0.7, 2.0, 0.7. `infinity` 0.5–1.0, (10°, 5°), 0.5, 1.0, 0.7.

### D.1.11 A still previewer

All `[inferred]` from the rules above; nothing here is a guess about values.

1. Choose the palette entry by D.1.2 from the camera's cluster (and fog region).
2. Per type: `N = min((int)(density × w³), pool left of 512)` with density = the lower bound (or any fixed pick in the bounds) and height factor 1.
3. Seed a private LCG per type; place N particles uniformly in [0, w)³ and draw their radius, rates, rotation, sequence, sprite index, colour and alpha as in D.1.4. This **is** the engine's distribution at any time (D.1.4), so no simulation is needed for a still.
4. For modes 1 and 2 the picture needs a direction. Use the steady velocity: `v = current + (0, 0, 3.2087 × b × M / k)` with `current = wind.velocity.lower × palette.wind_magnitude × normalize(palette.wind_direction) × (simple wind ? 1 : 1 − weight)`, damped by `1 − damping` with `uses damped wind`. For acceleration-driven insects any unit vector does (mode 0 ignores it).
5. Draw by D.1.7–D.1.9: 27 boxes around the camera, frustum + depth-w clip, depth fade, polyhedra exclusion, quads built in world space (drop c26–c28), blend by the table, depth test without depth write, sorted with the other transparent geometry by the batch centroid.
6. An animated preview adds D.1.5 per frame and D.1.6 per 1/30 s.

---

## D.2 Do the difficulty `not placed` bits act? (item 9a)

**No, in neither build.** Bits 1–3 (`on easy/normal/hard`) of the placement word at +4 are never read by game code. A previewer should show every placement whose bit 0 is clear, at every difficulty.

Method:
1. **Every reader of the difficulty.** HCEX: the level lives at `game_globals->options.difficulty` (+0xE). All 22 references to `game_globals` were listed; only `game_difficulty_level_get` 0x836882B8, `…_get_ignore_easy` 0x836882C8 and `…_set` touch +0xE `[read]`. Their callers (15): `encounter_create`, `ai_scripting_allegiance`, `game_difficulty_get_value`, `game_difficulty_get_team_value` (damage, AI, vitality), `game_state_initialize_for_new_map`, `main_won_map`, `player_profile_save_level_completed`, `save_film_begin_recording`, `hcex_cine_process_start`, four achievement checks, and the two script functions `game_difficulty_get(_real)`. None is in objects or scenario placement. MCC: the word is at `game_globals` (0xF5331C) +0x158; all 90 references to the pointer were scanned for a +0x158 access within 12 instructions: only the three accessors 0x54C5B0, 0x54C5C0, 0x54C5E0. The 22 call sites of the getters were each read: encounter creation 0x4CED80, allegiance 0x4C8C40, difficulty value tables 0x56E2A0/0x56E340, six `game_incidents.cpp` functions, `main_won_map` 0x611CE0, game state 0x864A60, profile 0x8697F0, scavenger-hunt reporting 0x80A330, six achievement checks (0x60E4DD, 0x8F8AC0, 0x8F8BEA, 0x8F8C20, 0x8F8D10, 0x8F8DE8), two script thunks (0x5A7C48, 0x5A7C98). None is a placement function.
2. **Every walker of the placement blocks.** MCC: callers of `scenario_get_object_type_scenario_datums` 0x7FECE0 (11) and of `object_new_from_scenario` (2) were read: `object_types_place_all` 0x7FE5D0 and `object_new_from_scenario` 0x804AE0 test `& 1` only; `object_new_by_name` 0x804A60, the object-names postprocess 0x7FD1B0, three network-simulation functions (0x74DFB0, 0x74E360, 0x74E7A0), a datum accessor 0x809EA0 (its one caller 0x746590 reads the name only), two vehicle respawn functions (0x8E4C80, 0x8E5230: position and yaw) and a debug dump (0x8F93E0) read no flag; `hs_object_create` reads bit 4 (below). A scan of the 308 functions that call `global_scenario_get` for the nine placement-block offsets as operands found no other reader (hits were other structs; each was opened). HCEX: `object_new_from_scenario` 0x836F2248 and `object_types_place_objects` 0x83702C10 test `placement_flags & 1` only; the other callers of the datum getter are `object_new_by_name`, `vehicle_update` and `hcex_dump_scenery_by_type`.

Not covered: Sapien and the tools (out of scope); level scripts, which can still branch on `game_difficulty_get` and call `object_create` themselves.

**Bit 4 `use player appearance` and `appearance player index` (+36, byte)** `[read]` MCC `hs_object_create` 0x5B4730 (the body of script `object_create`, `object_create_anew` 0x5B4860 and the `_containing` forms): after `object_new_by_name` succeeds, if bit 4 is set: user = the byte at +36, or the first mapped user when that one is not; the object records that user's player (`player_mapping` output-user table): bipeds, weapons and scenery at object datum +124, vehicles at +780. MCC-only (HCEX `hs_object_create` 0x837F7CE0 is a bare wrapper), script-created objects only, never at initial placement. It has no effect on which objects exist.

Also `[read]` MCC 0x804A60: `object_new_by_name` sets a global to placement index + 1 around the creation; HCEX clears `initial_placement` instead. Either way bit 0 does not block script creation.

R2 open question 17, closed in passing `[read]` MCC 0x59DB10, 0x59C2B0, 0x59DAD0, 0x59C170: the three MCC-only calls in `object_types_place_all` save the players' two combined-PVS bit vectors (players globals +136, +200, 64 bytes each), recompute them, and restore them after scenery and light fixtures are placed. Nothing for a previewer.

---

## D.3 Rotation conventions (item 9b)

`[read]` HCEX `vectors3d_from_euler_angles3d` 0x836FD498 → `matrix4x3_rotation_from_angles` 0x83705908 (stores checked in disassembly) → `matrix4x3_to_point_and_vectors`; MCC 0x7BE560 → 0x7B25F0 → 0x7B2E70 (identical; argument order checked in disassembly).

Placement `rotation` (+20) is three floats **in radians**: **[0] = yaw, [1] = pitch, [2] = roll** (Guerilla shows degrees). With `cy = cos yaw`, `sy = sin yaw`, `cp`, `sp` for pitch, `cr`, `sr` for roll:

```
forward = ( cy·cp,   sy·cr − sp·sr·cy,   sp·cr·cy + sy·sr )
left    = ( −sy·cp,  sp·sr·sy + cy·cr,   cy·sr − sp·cr·sy )
up      = ( −sp,     −cp·sr,             cp·cr )
```
`object_new_from_scenario` passes `forward` and `up` to the object; `left = up × forward`.

As a matrix with columns (forward, left, up), local → world: **M = Rx(roll) · Ry(−pitch) · Rz(yaw)**, standard right-handed rotations. So yaw is applied first, then pitch about the **world** Y axis (positive pitch lifts +X towards +Z), then roll about the **world** X axis. Checks: yaw only → forward (cy, sy, 0); pitch only → forward (cp, 0, sp), up (−sp, 0, cp); roll only → left (0, cr, sr), up (0, −sr, cr). With yaw 90° and pitch p the object keeps forward = +Y and banks sideways: pitch and roll are not about the object's own axes.

Two-angle and one-angle forms `[read]`:
- `vector3d_from_euler_angles2d(yaw, pitch)` HCEX 0x836FD4F8, MCC 0x7BCB00: `(cos yaw · cos pitch, sin yaw · cos pitch, sin pitch)`. `real_euler_angles_2d` stores yaw first. Used for sky light directions (R1 §4.4) and wind.
- `euler_angles2d_from_vector3d` HCEX 0x836FD428, MCC 0x7B6690: `yaw = atan2(j, i)`, `pitch = atan2(k, sqrt(i² + j²))`.
- `vector3d_from_angle(facing)` HCEX 0x836FD580, MCC 0x7BCAC0: `(cos, sin, 0)`.

---

## D.4 gbxmodel at load (item 9c)

`[read]` MCC model group postprocess 0x7D9E60–0x7DB5DA (disassembly; one body for `mode` and `mod2`). It is called by `tag_group_postprocess` 0x8AB5F0 from `tag_load` 0x8AECB0 with its second argument = load flags & 1. **Every game call site of `tag_load` passes flags 0 or 2** (32 direct sites; the 33rd, the child-reference loader at 0x8AF76C, passes its parent tag's own bit), so the full path below runs in the game; with the flag set (editor load) only step 12 runs. HCEX is a cache build and has no model postprocess (no such name; its tags arrive processed).

| # | What | Where |
|---|---|---|
| 1 | `base map u-scale` (+48) = 1 if 0; `base map v-scale` (+52) = 1 if 0. Kit: both 0 in 264 of 469 models `[tag]` | 0x7D9E94 |
| 2 | Every part: `prev/next filthy part index` (+6, +7) both 0 → both −1 | 0x7D9EF8 |
| 3 | Every permutation: word at +36 (pad) = `atoi` of the text after the last `-` in its name, 0 without one (the variant number R2 §1.4 uses) | 0x7D9F70 |
| 4 | With `flags` bit 0 (`blend shared normals`): vertex normals are blended across vertices that share a position. Not transcribed. Kit: 4 models `[tag]` | 0x7D9FD1–0x7DA8E8 |
| 5 | Every uncompressed vertex (68 bytes): node index (+56, +58) = −1 → index 0 and its weight (+60, +64) = 0 | 0x7DA980 |
| 6 | Vertex buffer (type 4) and index buffer per part; index count = triangles × 3, minus 1 when the last index is −1 (strip) | 0x7DA9D9 |
| 7 | Every node: rotation must be unit within 0.001 and finite ("found bad quaternion in model"); node +104 (52-byte pad) = **inverse of the node's default world matrix** (local from translation +40 and rotation +52, multiplied down the tree, then inverted) | 0x7DAAB0–0x7DACE3 |
| 8 | Every part: `centroid primary/secondary node` (+8, +10) and weights (+12, +16) recomputed: per-node sums of vertex weights, the two largest, normalised to sum 1 (primary weight 1 if the sums are 0) | 0x7DAD24–0x7DAECB |
| 9 | **Detail cutoffs reversed in place**: +8 ↔ +24 and +12 ↔ +20. After load +8 = super low, +12 = low, +16 = medium, +20 = high, +24 = super high: the `detail_cutoff_pixels[5]` of R2 §9 | 0x7DAEDA–0x7DAEFB |
| 10 | If `markers` (+172) is empty: built from every permutation's `markers` (80 bytes): one marker per distinct name (stored lower-case), one instance per source (region index, permutation index, node index = byte of +32, translation = +52, rotation = +36); the permutation's own marker block is then emptied; markers and their instances are sorted (`qsort`, comparators 0x7DB6D0, 0x7DB690 not read). Kit: `markers` is empty in 468 of 469 models `[tag]`, so this runs for nearly all of them | 0x7DAF14–0x7DB2A4 |
| 11 | Node order check (first child > own index, parent < own index), else "failed to load model" | 0x7DB2B3 |
| 12 | **Node counts**: words +28, +30, +32, +34, +36 = the highest node index used by the vertices of the geometries at super low, low, medium, high, super high (through the part's local node table with part flag bit 1). So these too end up in the reverse of the order the tag field names give | 0x7DB360–0x7DB5C7 |

Not written at load: `node list checksum` (+4; no store to it in the function), `flags`.

The part block proc 0x7DB5E0 only releases the buffers. With the MCC rule that every model but one draws at super-high detail (R2 §9), a previewer needs 1, 3, 5, 10 and, if it ever culls by size, 9: the model is hidden when `pixels < cutoff[0]`, and after the swap `cutoff[0]` is the tag's `super-low cutoff` (last of the five floats in the file).

---

## D.5 Mirrors (item 9d)

**Mirrors are drawn in MCC by default.** HCEX has the same code path.

### D.5.1 When

`[read]` MCC `render_player_frame` 0x826C30, HCEX 0x83707728. The mirrored view is rendered when all hold:
1. `main_get_window_count() == 1` (MCC 0x60F570: 1 when either of two game-state tests, 0x553EC0 or 0x511C10, holds or there is at most one local player; else the local player count, at most 4).
2. `structure_visibility_find_mirror(camera, frustum, &mirror)` (MCC 0x896110, HCEX 0x837C5268).
3. `rasterizer_globals.alpha_render_targets_disabled` is false (MCC byte 0xC55136; set only by the `-dpdebugger` command-line switch, MCC 0x83E890).

The reflection pass has one more toggle, MCC byte 0xC55151 (default 1, read only by the two mirror functions), and needs the debug drawing mode off.

`structure_visibility_find_mirror`: for every cluster in the camera cluster's PVS, every element of `clusters[c].mirrors` (64 bytes: `plane` @0, `shader` @36 with tag index @48, `vertices` @52 of 12-byte points): the polygon is projected and clipped to the frustum's screen rectangle; if any of it remains the mirror is "visible". The result (`render_mirror`, 28 bytes) takes that mirror's plane and cluster index; the **last** visible mirror wins, and a second one with a plane differing by ≥ 0.0001 in any component only logs "two mirrors visible with different planes". **One mirror plane per frame.** For an environment shader the result also copies shader +780 and +784 (`index_of_refraction`, `depth`: pads in the tag, zero in all three kit mirror shaders `[tag]`).

### D.5.2 The mirrored camera and clip plane

`[read]` MCC `render_camera_mirror` 0x829370, HCEX 0x8376B738; HCEX type `render_camera` (position 0, forward 12, up 24, `mirrored` 36, `z_near` 60, `z_far` 64, `mirror_plane` 68). With plane (n, d) and `index_of_refraction == 0`:

```
if |dot(forward, n)| < 0.0125:                       (camera nearly edge-on)
    n' = normalize(n + forward × 0.005859375)
    d' = dot(n', position − (dot(n, position) − d) × n)
    use (n', d') below
position' = position − 2 (dot(n, position) − d) n
forward'  = forward reflected in n
up'       = −(up reflected in n)
mirrored' = !mirrored;   z_near' = 0;   mirror_plane' = the original (n, d)
```
`up` is negated after reflection: the basis stays right-handed and the picture in target 2 is upside down relative to a true mirror image; the sampler undoes it (D.5.4).

`render_camera_build_frustum` MCC 0x827C90: when `z_near == 0` the near plane of the projection is **`mirror_plane`** transformed to view space (an oblique near plane written into the z row of the projection matrix, frustum +324); with a non-zero `z_near` it is the ordinary plane. So the mirrored view is clipped exactly at the mirror. A GL previewer can use a clip distance or an oblique projection `[inferred]`.

With `index_of_refraction ≠ 0` the function takes another branch (camera shifted along the normal, no reflection); no kit tag reaches it.

### D.5.3 What the mirrored view draws

`render_window(local player −1, mirrored camera, its frustum, …, target 2, 0, 0)`, with `render.cluster_index` temporarily set to the mirror's cluster (so visibility is the PVS of the mirror's cluster) and profiling off. `render_window` MCC 0x827110 has a single target test: the HUD is drawn only for target 1. Every scene pass runs, but inside the mirrored view:
- no first-person weapon and no weather (both need a local player);
- no mirror reflection pass (it requires target 1), and **glass with reflection type 2 is not drawn at all** (below).

The main view then runs with its "mirror rendered" argument set (MCC window parameter byte 0x563229C).

### D.5.4 How the main view uses it

**Environment shaders** `[read]` MCC `structure_render_reflection_mirrors` 0x894250, `_rasterizer_environment_reflection_mirrors_begin` 0x84D160, `_rasterizer_environment_reflection_mirror_draw` 0x84CD60 (R1 pass 13, after the reflection lightmap mask). It runs over the frame's whole structure triangle list, not over the `mirrors` block: **every surface whose `shader_environment` has reflection `flags` (+720) bit 0 `dynamic mirror` and a perpendicular (+756) or parallel (+760) brightness above 0** gets the pass, when a mirror was rendered and the target is 1.

| Item | Value |
|---|---|
| State | CULLMODE 3; COLORWRITEENABLE 7; blend on, **SRCBLEND 7 (DESTALPHA), DESTBLEND 2 (ONE)**, ADD; alpha test off; ZENABLE 1, ZFUNC 3 (EQUAL), no depth write |
| Effect | 38 `env_reflection_mirror_flat`; 39 `…_flat_specular` with shader flag (+40) bit 1 `bump map is specular mask`; vertex shader 17 `environment_reflection_mirror`, declaration 0 |
| Textures | 0 = bump map (+308; wrap, linear); 1, 2 = one global cube map set directly (clamp; the shader source calls it vector normalization `[src]`); 3 = **render target 2** (clamp, linear) |
| Vertex constants c10–c12 | (run-time bump scale x, y from +312/+316, two screen-size terms), (1,0,0,u-offset), (0,1,0,v-offset) from the base-map animation |
| Pixel constants | c0 = (−camera forward, 1 if there is no bump map else 0); c1 = (perpendicular colour +680, perpendicular brightness); c2 = (parallel colour +692, parallel brightness) |

`[src]` `vsh/environment_reflection_mirror.vsh`: `T3 = (clip.x + clip.w, clip.y + clip.w, 2·clip.w, 2·clip.w)`, so `T3.xy / T3.w = (ndc.xy + 1) / 2`: the fragment's own screen position, with no vertical flip (that is what the negated `up` compensates). `fx/env_reflection_mirror_flat.psh`:
```
R = mirror(T3.xy / T3.w);   S = R⁸
f = dot(N, E)²              (E = c0.xyz; N = bump normal, or the world normal when c0.w = 1)
tint = lerp(parallel colour, perpendicular colour, f);   att = lerp(parallel brightness, perpendicular brightness, f)
out.rgb = lerp(S, R, tint) × att            (× bump rgb in the _specular variant)
```
added to the frame scaled by destination alpha (the reflection mask of R1 §2.7).

**Glass** `[read]` MCC `rasterizer_transparent_geometry_group_draw` 0x85F3B0 case 9: reflection type (glass +138) = 2 → the group's passes (tint, reflection, diffuse) run **only when a mirror was rendered this frame and the target is 1**; otherwise the glass surface is skipped completely (so it vanishes in split screen and inside the mirrored view). Its reflection pass samples target 2 through `fx/transparent_glass_reflection_mirror.psh` `[src]`, the same formula with `specular mask = lerp(Diff.a × params.x, bump.rgb, params.z)`. The pass body (MCC 0x84ED40) was not read.

`shader_is_mirror` (HCEX 0x83755798: environment with `dynamic mirror`, or glass with reflection type 2) has no caller in HCEX and no counterpart was found in MCC: it is what the tools use to build the `mirrors` block `[inferred]`.

### D.5.5 Kit

`[tag]` 19 mirrors in 5 sbsps, 3 shaders:

| sbsp | Mirrors | Plane | Shader |
|---|---|---|---|
| `levels\b30\b30a` | 8 in cluster 48 | z = 9.95, four facing up and four down | `levels\b30\shaders\glass floor mirror` (`shader_transparent_glass`, reflection type 2, reflection map `levels\b30\bitmaps\cube map forerunner interiors`) |
| `levels\b30\b30b` | 8 in cluster 14 | z = −14.915, both ways | same |
| `levels\b40\b40_c` | 1 in cluster 11 | z = 73.83, up | `levels\b40\shaders\b40_ctrlmirror` (`shader_environment`, `dynamic mirror`, type bumped cube-map, bump `levels\b40\bitmaps\b40_ctrlmirror_bump`, brightness 1 / 1, perpendicular colour (0.27, 0.35, 0.58), parallel (0.46, 0.61, 0.85)) |
| `levels\c40\c40_c` | 1 in cluster 11 | z = 73.826, up | same shader |
| `digsite\levels\spasm\spasm` | 1 in cluster 2 | z = 46.78, up | `digsite\levels\spasm\shaders\floor mirrored` (`shader_environment`, `dynamic mirror`, no bump, brightness 1 / 1, perpendicular white, parallel black) |

All are horizontal floors. A previewer without the mirror pass should still draw the two environment floors (their ordinary passes are unaffected) and must decide what to do with the b30 glass floor, which the engine itself drops whenever no mirror view exists.

---

## D — Closed from the R1/R2 open-question lists

- **R1 #8** weather rendering in MCC: D.1 (selection, data, motion, render, draw, kit).
- **R1 #16** (partly): everything that goes through `build_sprite`/`build_sprites_end` is **queued** as a transparent group and drawn in the sorted transparent pass, not at pass 17. Verified for weather; the other callers of the queue function's thunk 0x834200 (0x811534, 0x82AE60) and contrails were not opened.
- **R1 §9.2** mirrors: conditions, camera, clip plane, contents, sampling (D.5).
- **R1 §9.4** note corrected: fog region with weather palette −1 falls back to the cluster.
- **R2 #1** difficulty bits: no reader (D.2).
- **R2 #2** bit 4 and `appearance player index`: MCC `hs_object_create` only (D.2).
- **R2 #4** Euler convention (D.3).
- **R2 #5** cutoff reversal: read (D.4 step 9), plus the node-count order (step 12).
- **R2 #17** MCC-only calls in `object_types_place_all`: PVS save/recompute/restore (D.2).

## D — Still open

| Item | What was tried |
|---|---|
| `seed_random_direction3d` (MCC 0x7B42A0) and `rgb_colors_interpolate` (MCC 0x4E6DC0) bodies | Decompiled to the scratch dir, not transcribed; only needed for bit-exact particles and the hsv colour flags (2 kit types) |
| Collision flag 1 in `collision_test_vector` | Flags read; that 1 alone tests nothing is inferred from the particle behaviour, the collision code was not opened |
| Zsprite and multitexture effect paths (c18/c19, texture-1 animation `sub_875A00`) | Dispatch read; constants not transcribed. No kit weather type uses them; effect particles may |
| `blend shared normals` at model load (MCC 0x7D9FD1–0x7DA8E8) | Located, not transcribed; 4 kit models |
| Marker sort comparators (MCC 0x7DB6D0, 0x7DB690) | Not read |
| Glass mirror reflection pass body (MCC 0x84ED40) and consumers of the camera `mirrored` flag | Only the gate and the shader source read |
| `render_mirror` refraction branch (shader_environment +780/+784) | Read in `render_camera_mirror`; unused by kit tags, not transcribed |
| Callers 0x811534 and 0x82AE60 of the dynamic-geometry queue; contrails (R1 #16 remainder) | Xrefs only |
| R1 #17 `transition structure bsp` | Not looked at |
| `weather_particle_system.flags` (@0) and the palette's scale-function names | No reader among the functions read; no whole-binary scan |

## D — Functions named this round (MCC database, 35)

HCEX = Bungie's name, matched by structure, constants and asserts. D = descriptive.

| Name | MCC | HCEX | Kind |
|---|---|---|---|
| `weather_particle_system_render` | 0x530580 | 0x8373CF90 | HCEX |
| `weather_particle_system_update` | 0x530F80 | 0x8373CD20 | HCEX |
| `weather_particle_system_wrap_point` | 0x531280 | 0x8373C548 | HCEX |
| `weather_particle_update_physics` | 0x5316F0 | 0x8373CA78 | HCEX |
| `weather_particle_system_new_particle` | 0x52FEA0 | 0x8373C250 | HCEX |
| `weather_particle_system_new` | 0x52FD30 | 0x8373C108 | HCEX |
| `weather_particle_system_postprocess` | 0x52FA50 | — | D |
| `weather_particle_systems_dispose` | 0x531380 | 0x8373C210 | HCEX |
| `weather_particle_systems_dispose_from_old_map` | 0x5313A0 | 0x8373C1F0 | HCEX |
| `weather_particle_systems_initialize` | 0x5313C0 | 0x8373C088 | HCEX |
| `weather_particle_systems_initialize_for_new_map` | 0x5313F0 | 0x8373C0C0 | HCEX |
| `scenario_location_underwater` | 0x8719D0 | 0x83704828 | HCEX |
| `scenario_fog_region_index_from_location` | 0x870B20 | — | D |
| `scenario_get_current` | 0x873A70 | by name | HCEX |
| `scenario_get_current_from_weather_palette` | 0x873B80 | 0x837C2020 | HCEX |
| `wind_initialize_for_new_map` (range also holds `wind_update` at 0x873E30) | 0x873DE0 | 0x837C1FD8 | HCEX |
| `point_physics_update` | 0x826150 | 0x836E0788 | HCEX |
| `point_physics_initialize_for_new_map` | 0x8260F0 | 0x836E0618 | HCEX |
| `build_sprites_begin` | 0x8338B0 | by name | HCEX |
| `build_sprite` | 0x832620 | by name | HCEX |
| `build_sprites_end` | 0x833950 | by name | HCEX |
| `game_difficulty_level_get` | 0x54C5B0 | 0x836882B8 | HCEX |
| `game_difficulty_level_get_ignore_easy` | 0x54C5C0 | 0x836882C8 | HCEX |
| `game_difficulty_level_set` | 0x54C5E0 | 0x836882A8 | HCEX |
| `hs_object_create` | 0x5B4730 | 0x837F7CE0 | HCEX |
| `hs_object_create_anew` | 0x5B4860 | 0x837F8990 | HCEX |
| `vectors3d_from_euler_angles3d` | 0x7BE560 | 0x836FD498 | HCEX |
| `matrix4x3_to_point_and_vectors` | 0x7B2E70 | by name | HCEX |
| `vector3d_from_angle` | 0x7BCAC0 | 0x836FD580 | HCEX |
| `euler_angles2d_from_vector3d` | 0x7B6690 | 0x836FD428 | HCEX |
| `tag_group_postprocess` | 0x8AB5F0 | — | D |
| `tag_load` | 0x8AECB0 | — | D |
| `main_get_window_count` | 0x60F570 | by name | HCEX |
| `rasterizer_profile_enable` | 0x855560 | by name | HCEX |
| `players_compute_combined_pvs` | 0x59C170 | — | D |

Already named by another researcher when reached (left alone): `_rasterizer_dynamic_unlit_geometry_draw` 0x846980, `matrix4x3_rotation_from_angles` 0x7B25F0, `vector3d_from_euler_angles2d` 0x7BCB00, `build_sprite_prepare_for_window` 0x833370.

---

# E. Decal geometry: building and drawing one placed decal (Halo CE, MCC build)

Round 3, researcher E. Finishes R2 §5.2 (`decal_new` / `decal_new_from_collision`), closes R2 §13 #7 and #4.

Sources. `[read]` MCC = `haloce_mcc_tag_test.exe`, HCEX = `HCEX_Release.xex`. `decal_new_from_collision` does not decompile in HCEX (Hex-Rays returns nothing; R2 had the same); for that one function HCEX evidence is its call sequence and the struct types, and the arithmetic is MCC's, read from the decompile and checked against the disassembly wherever x87/libm calls hide operands (random angle, wrap angle sign, colour packing). For the other functions an HCEX address without "by name" or "by call position" means the HCEX body was read too; the postprocess (E.3) and the MCC batching code have no HCEX counterpart read. Tag offsets are decimal. All arithmetic is `float32` unless said otherwise; `cos`, `sin`, `acos`, `sqrt` are evaluated in double on the float32 argument and rounded back.

A transcription of this section in Python (float32 emulation, brute-force ray instead of the BSP walk) is in `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/E/py/decal_ref.py` with drivers `run_ref.py` / `run_stats.py` (the `numpy.py` beside them is a small float32 stand-in, not NumPy). It was run over every runtime decal of a10 (7 BSPs), a30_a, b30, bloodgulch and boardingaction: see E.6. It proves the text is self-consistent (windings, uv range, wrap pass), not that it matches the game pixel for pixel: nothing here was compared with a running game.

## E.1 Inputs

| Thing | Where | Layout |
|---|---|---|
| Runtime decal | `sbsp` +600 `runtime decals`, 16 bytes, **little-endian** in loose tags (R2 §0) | `position` float3 @0; `palette_index` byte @12; unused @13; `yaw` signed byte @14; `pitch` signed byte @15. HCEX type `structure_runtime_decal` has exactly these members `[read]` |
| Cluster range | `sbsp` +308 `clusters[c]` (104 bytes): first runtime decal index (short @12, −1 = none), count (word @14) | read by `structure_decals_update` and `structure_decals_create_for_cluster` `[read]` MCC 0x894A80, 0x8946A0; HCEX 0x837E2E00 |
| Definition | `scenario` +948 `decal palette[palette_index]` (16-byte tag reference) | `decal` tag, fields below |
| Collision BSP | `sbsp` +176 `collision bsp[0]` (96 bytes): `planes` +12 (16: normal, d), `surfaces` +60 (12), `edges` +72 (24), `vertices` +84 (16: point @0) | surface: `plane` int @0 (bit 31 = use the negated plane, low 31 bits = plane index), `first edge` int @4, `flags` byte @8 (bit 0 two sided, 1 invisible, 2 climbable, 3 breakable), `material` short @10. edge: `start vertex` @0, `end vertex` @4, `forward edge` @8, `reverse edge` @12, `left surface` @16, `right surface` @20 |

`decal` tag fields used (268 bytes; HCEX type `decal_definition`): `flags` word @0 (bit 0 geometry inherited by next decal in chain, 1 interpolate color in hsv, 2 more colors, 3 no random rotation, 4 water effect, 5 SAPIEN- snap to axis, 6 SAPIEN- incremental counter, 7 animation loop, 8 preserve aspect, 9 disabled in remastered by blood setting); `type` @2 (0 scratch, 1 splatter, 2 burn, 3 painted sign); `layer` @4 (0 primary, 1 secondary, 2 light, 3 alpha-tested, 4 water); `next decal in chain` @8 (tag index @20); `radius` bounds @24, @28; `intensity` bounds @44, @48; `color lower bounds` @52, `color upper bounds` @64; `animation loop frame` @88, `animation speed` @90; `lifetime` bounds @120, @124; `decay time` bounds @128, @132; `framebuffer blend function` @192; `map` @216 (tag index @228); run-time `maximum sprite extent` float @252; run-time incremental counter word @256.

`bitmap` tag fields used: `type` @0 (3 = sprites); `sequences` @84 (64 bytes; `sprites` block @52); sprite (32 bytes): `bitmap index` short @0, `left` @8, `right` @12, `top` @16, `bottom` @20, `registration point` @24, @28; `bitmaps` @96 (48 bytes; `width` short @4, `height` short @6).

**Direction** `[read]` MCC `structure_decals_create_for_cluster` 0x8946A0 + `vector3d_from_euler_angles2d` 0x7BCB00; HCEX 0x837E2E00 + 0x836FD4F8. Confirms R2:

```
yaw   = (float)yaw_byte   * 0.02473695      // pi/127
pitch = (float)pitch_byte * 0.012368475     // (pi/2)/127
direction = (cos(yaw)*cos(pitch), sin(yaw)*cos(pitch), sin(pitch))
decal_new(definition, &runtime_decal.position, &direction, radius_modifier 1.0, permanent 1, forced_sequence -1, editor_geometry 0)
```

## E.2 `decal_new`: gate, seed, ray

`[read]` MCC 0x5209D0, HCEX 0x83742E78.

1. Gate: return unless `decals_enabled` (MCC byte 0xC04D68, default 1) and (`rasterizer_debug_options.draw_environment_decals` (0xC5514D, default 1) or (permanent and `layer == 3`)).
2. Seed: the generator state is the **local** random seed (`get_global_local_random_seed_address()` MCC 0x7B4800 → 0x5544538; the global seed is the neighbour at 0x5544534 and is not touched). For a permanent decal the old value is saved, the seed is set to `bits(position.x) ^ bits(position.y) ^ bits(position.z) ^ 0xDEADC0DE` (the three float32 bit patterns of the runtime decal position) and the old value is restored on exit. So a placed decal neither reads nor disturbs game randomness, and its result is a pure function of the 12 position bytes, the direction, the definition and the BSP.
3. Generator (inlined in MCC, `real_seed_random_range` 0x83722F98 / `seed_random_range` 0x83723008 in HCEX):

```
step():            seed = seed * 1664525 + 1013904223 (mod 2^32);  h = seed >> 16          // 0..65535
real(lo, hi):      ((float)h * 0.000015259022f) * (hi - lo) + lo                              // 0x37800080, about 1/65535
range(count):      ((uint32)(h * (int16)count)) >> 16                                         // 0..count-1
```

4. Ray: `collision_test_vector(0x100061, position, direction, ignore_object NONE, &collision)` `[read]` MCC 0x81EE60, HCEX 0x83773188. Flag bits: 0x1 front-facing surfaces only (bits 0/1 select the facing in the code; that bit 0 is "front" is the engine's usual convention and fits the run in E.6, `[inferred]`); 0x20 structure; 0x40 media (the cluster's water/fog plane; a nearer media hit sets `type` 0); 0x100000 keep the hit point in its leaf (below). Bits 0x4/0x8/0x10 (ignore two-sided / invisible / breakable) are **clear**, so such surfaces stop the ray. The segment is `position + t × direction`, `t ∈ [0, 1]` (`collision_bsp_test_vector` clamps its maximum t to 1: MCC 0x8155D0, HCEX 0x837E22D0). The direction is unit length, so the surface must lie within 1.0 world unit of the runtime position (which already sits 0.1 behind the scenario position, R2 §5.1).
5. Continue only if the ray hit, `collision.type == 2` (structure) and the definition's `flags` bit 4 (`water effect`) is clear. That bit is not authored: the postprocess (E.3) sets it exactly when `layer == 4`, so water-layer decals are never created by this path (HCEX `decal_new_from_media_collision` 0x83741398 is an empty function).

Taken from the hit (`collision_result`, same offsets in both builds): `point` @24 = `position + direction × t`; `plane` @36 (the surface's plane, negated when the plane designator's bit 31 is set, so the normal faces the ray origin); `surface_index` @68; `location.cluster_index` @16 (cluster of the leaf at the hit). `material` is not used.

Leaf fix-up (flag 0x100000): if the leaf found for `point` differs from the leaf the BSP walk ended in, `point += plane.n × 0.00024414062` (1/4096) and the location is looked up again; only if no leaf is found there is the point stepped back along the ray (steps of 0.00024414062 / |dot(n, direction)|, or 0.03125 when that dot is 0) until one is. In the normal case the decal origin moves 1/4096 along the normal.

Observed with the transcription: a placed decal's ray normally hits at t ≈ 0.101; decals whose surface is more than 1 unit away produce nothing (3 of the 549 run in E.6).

## E.3 Definition postprocess (run when the `decal` tag loads)

`[read]` MCC `decal_definition_postprocess` 0x51F6E0 (assert file `decal_definitions.c`; it is the postprocess proc of the `decal_block` definition, pointer at MCC 0xC04AD8; no HCEX name found). The values in loose tags are the authored ones; the game uses the ones below. The first seven rows run only when the proc's second argument is 0, the last two always. That 0 is the game's load mode is `[inferred]`: it is the only reading under which the 27 placed `blood elite smear` decals (intensity 0..0 in the tag) are visible at all.

| Field | Rule |
|---|---|
| `intensity` | both bounds 0 → both 1.0 |
| `lifetime` | lower 0 and upper > 0 → lower 0.03125; then upper = max(upper, lower) |
| `radius` | lower 0 → lower 0.125; then upper = max(upper, lower) (kit: `bullet holes\sniper` is 0.085..0.075 → 0.085..0.085) |
| `animation speed` | clamped to 1..120 |
| colours | both `color lower bounds` and `color upper bounds` black → both white |
| `flags` bit 4, `layer` | bit 4 = (`layer == 4`) |
| `flags` bit 3 | set when bit 5 (`snap to axis`) is set **and `game_in_editor()`**. `game_in_editor` (MCC 0x531B70) returns constant 0 in tag_test, so in the game bit 5 does nothing without bit 3 |
| `maximum sprite extent` @252 | recomputed, the stored value (16.0 in every kit tag) is ignored: no `map` → 16.0; else the maximum, over every sprite of every sequence of `map`, of `reg.x × W`, `reg.y × H`, `((right − left) − reg.x) × W`, `((bottom − top) − reg.y) × H` (W, H = width, height of `bitmaps[sprite.bitmap index]`), starting from 0. A bitmap without sprites gives 0 (not used: only sprite bitmaps read it) |
| counter @256 | 0 |

## E.4 `decal_new_from_collision`

`[read]` MCC 0x520BC0 (decompile + disassembly); HCEX 0x83741948 call sequence only: `projection_from_vector3d`, `normalize3d` (twice each), `real_seed_random_range`, `cos`, `sin`, `perpendicular3d`, `seed_random_range`, `real_seed_random_range`, `decal_sprite_get_bounds`, `_texture_cache_bitmap_get_hardware_format`, `decal_projection_create`, `decal_clip_to_surface`, `angle_between_normals3d` ×2, `cos`, `sin`, `matrix4x3_rotation_from_axis_and_angle`, `matrix4x3_transform_point`, `matrix4x3_transform_normal` ×3, `decal_projection_create`, `decal_clip_to_surface`, `normalize3d`, `rasterizer_decal_vertices_new`, `decal_insert`, `rasterizer_decal_vertices_lock`, `floor` ×2, `game_time_get`, `real_seed_random_range` ×4, `rgb_colors_interpolate`, `rasterizer_decal_vertices_unlock`: the same order as MCC.

The function loops over the chain: `definition = first; do { … } while ((definition = next decal in chain) != NONE)`. `n` below is the collision plane normal, `d` the direction ("velocity"), `O` the collision point.

### E.4.1 Order of random calls (per definition)

| # | Call | Drawn when | Source line |
|---|---|---|---|
| 1 | rotation angle: `step()` | only on the random-rotation branch of E.4.2 | decals.c 1789 |
| 2 | sequence: `step()` | unless a sequence is forced (never for placed decals) or (`game_in_editor()` and bit 6): never skipped in the game | 1827 |
| 3 | radius: `step()` | always | 1842 |
| — | (non-permanent only) `decal_insert` draws 1 or more for its lock lottery | not for placed decals | 506, 526 |
| 4 | lifetime: `step()` | only if geometry was produced | 2335 |
| 5 | decay time: `step()` | | 2336 |
| 6 | intensity: `step()` | | 2343 |
| 7 | colour interpolant: `step()` | | 2351 |

Nothing inside projection, clipping or wrapping draws. A definition that inherits geometry (previous definition's bit 0 set) skips 1–3 and reuses the previous basis, sequence index and radius; it still draws 4–7. If a definition produces no polygon the function **returns**: 4–7 are not drawn and the rest of the chain is not built.

### E.4.2 Basis (forward, left, up)

```
if !(flags & 8) or dot(d, n) >= -0.0001:                 // random rotation (also the fallback when d does not point into the surface)
    a = ((float)step() * 0.000015259022f) * 6.2831855f + 0.0f
    c = cos(a); s = sin(a)
    P = perpendicular3d(n);  Q = cross(n, P)
else:                                                    // aligned
    c = -1.0; s = 0.0
    if !(flags & 0x20):   P = cross(n, d);  Q = cross(n, P)
    else:                                                // snap to axis
        k = dominant_axis(d);  A = e[k] * (d[k] <= 0 ? -1 : +1)
        A2 = normalize3d(dot(n, d) <= 0 ? A - n : A + n)
        P = cross(n, A2);  Q = cross(n, P)
        if dot(P,P) < 0.0001 or dot(Q,Q) < 0.0001:       // axis parallel to the normal
            T = d - n * dot(n, d)
            k = dominant_axis(T);  A = e[k] * (T[k] > 0 ? +1 : -1)
            A2 = normalize3d(dot(A, n) <= 0 ? A - n : A + n)
            P = cross(n, A2);  Q = cross(n, P)
P = normalize3d(P);  Q = normalize3d(Q)                   // each left as is when its length < 0.0001
forward = Q*c - P*s;   left = Q*s + P*c;   up = n;   position = O        // real_matrix4x3 {scale, forward, left, up, position}
```

Helpers `[read]`:
- `perpendicular3d(v)` MCC 0x7B7C80, HCEX 0x836FC4C0: with ax, ay, az the absolute components: if `ay < ax or az < ax` then (`az < ay` ? `(v.y, −v.x, 0)` : `(−v.z, 0, v.x)`) else `(0, v.z, −v.y)`.
- `dominant_axis(v)` = `projection_from_vector3d` MCC 0x523F10, HCEX 0x836FBEF8: `if az < ay or az < ax: (ay >= ax ? 1 : 0) else 2`.
- `normalize3d` MCC 0x480500: length below 0.0001 → vector unchanged, returns 0.
- `cross(a, b)` is the usual right-handed product.

What it means: aligned without snap gives `forward` = d projected on the surface, `left` = normalize(d × n); with snap `forward` = the world axis nearest d (or nearest d's in-plane part when that axis is the normal) projected on the surface. In every branch `forward × left = −up`: seen from in front of the surface with `forward` pointing right, `left` points **down**, which is the texture's +v, so the image is not mirrored.

### E.4.3 Sequence, radius, extent

```
if forced_sequence != -1: seq = forced_sequence
else: seq = range(map.sequences.count)                    // random call 2; if seq >= count (count 0): error "Bernie doesn't understand…", seq = count - 1
sprite = 0                                                // always sprite 0 of the chosen sequence
radius = real(radius.lower, radius.upper) * radius_modifier   // random call 3; a modifier of 0 is replaced by 1
if map.type == 3 (sprites):
    bitmap_index = sequences[seq].sprites[0].bitmap_index
    uv_rect, extent = decal_sprite_get_bounds(definition, seq, 0, radius)
else:
    bitmap_index = 0
    aspect = (flags & 0x100) ? (float)bitmaps[0].height / (float)bitmaps[0].width : 1.0
    extent = (x0, x1, y0, y1) = (-radius, radius, -radius*aspect, radius*aspect)
    uv_rect = (u0, u1, v0, v1) = (0, 1, 0, 1)
```

The editor variant of call 2 (`game_in_editor()` and bit 6: `seq = counter; counter = (counter + 1) % count`, MCC call site 0x52169F) never runs in the game build. Random sprites are done with sequences: every kit sprite sheet has one sprite per sequence (E.6).

`decal_sprite_get_bounds` `[read]` MCC 0x523320, HCEX 0x837401C0, with `sp` the sprite, W, H the pixel size of `bitmaps[sp.bitmap_index]`:

```
uv_rect = (sp.left, sp.right, sp.top, sp.bottom)
aspect  = (flags & 0x100) ? ((sp.right - sp.left) / (sp.bottom - sp.top)) * ((float)H / (float)W) : 1.0
k  = radius / maximum_sprite_extent                       // E.3
sx = (float)W * k;   sy = ((float)H * k) * aspect
extent = ( -(sx * sp.reg.x),  ((sp.right - sp.reg.x) - sp.left) * sx,  -(sp.reg.y * sy),  ((sp.bottom - sp.reg.y) - sp.top) * sy )
```

So the sprite's registration point lands on the hit point and the sprite edge farthest from it (over the whole sheet) lies `radius` away.

Non-permanent decals only: if the bitmap is not yet in the texture cache the function returns here (`_texture_cache_bitmap_get_hardware_format`, MCC 0x4FEB60). Placed decals skip the test.

### E.4.4 `decal_projection_create(basis, extent)`

`[read]` MCC 0x522E70, HCEX 0x83740878. Result type `decal_projection` (140 bytes): basis @0, extent @52, plane @68, axis @84, sign @86, `decal_points2d[4]` @88, `texture_u_axis` @120, `texture_v_axis` @128, `texture_scale` @136.

```
plane.n = up;   plane.d = dot(up, position)
axis = dominant_axis(up);   sign = up[axis] > 0
(i, j) = MAP[axis][sign]                                  // the two world axes kept in 2D
corner3d = position + forward*ex + left*ey   for (ex, ey) in (x0,y0), (x1,y0), (x1,y1), (x0,y1)
points2d[c] = (corner3d[i], corner3d[j])                  // project_point3d
u_axis = points2d[1] - points2d[0];   v_axis = points2d[3] - points2d[0]
scale  = 1 / (v_axis.y * u_axis.x - u_axis.y * v_axis.x)
```

`MAP` = `global_projection3d_mappings` (MCC 0xB14104, read from the image): x negative (z, y), x positive (y, z); y negative (x, z), y positive (z, x); z negative (y, x), z positive (x, y).

Consequence: everything after this is 2D. Surfaces are projected by **dropping the dominant world axis of the projection normal**, not along the normal. The mapping keeps orientation: the edge-ring walk (E.4.5) of a surface that faces the same way as the projection is counter-clockwise in this 2D frame, which the clip's inside test relies on (borne out by the transcription run); a surface facing the other way comes out clockwise and is clipped to nothing.

### E.4.5 Surface walk and clip: `decal_clip_to_surface`

`[read]` MCC 0x51F9C0, HCEX 0x83740CA8 (both decompile; same rules). Signature: `(projection, geometry, surface_index, update_queue, radius, type, surface_queue, *queue_write_index, deviant_surface_list, *deviant_surface_count)`.

Wrap table `decal_wrap_parameters[type]` (MCC 0xA4D700, re-read): scratch, splatter, burn = (minimum wrap angle 40°, minimum skip angle 110°, radius exclusion multiplier 1.5, wrap on); painted sign = (10°, 10°, 1.5, wrap off). Degrees × 0.017453292.

Caller's first pass:

```
geometry = empty;  queue = [collision.surface_index];  deviant = [];  read = 0
while read < len(queue):  decal_clip_to_surface(P0, geometry, queue[read++], update_queue = true, …)      // queue and deviant list hold at most 1024
```

Edge ring of surface `s` (used everywhere below): `e = s.first_edge; do { edge = edges[e]; right = (edge.right_surface == s); A = vertices[right ? edge.start_vertex : edge.end_vertex]; B = vertices[right ? edge.end_vertex : edge.start_vertex]; neighbour = right ? edge.left_surface : edge.right_surface; e = right ? edge.reverse_edge : edge.forward_edge; } while (e != s.first_edge)`. The walk goes B → A along each edge.

`enqueue(edge)`: if the queue has room and `fast_vector_intersects_sphere(A, B − A, projection.position, multiplier × radius)` and `neighbour != NONE` and `neighbour` is not already anywhere in the queue: append it. The sphere test (MCC 0x7B6A10, HCEX 0x836FDDE0) is "the segment A–B comes within the radius of the centre"; exactly: with `D = A − centre`, `b = dot(B − A, D)`, `c = |D|² − r²`, `a = |B − A|²`: true if `c < 0`, else false if `b >= 0` or `b² − a·c < 0`, else true if `−a − b < 0` or `b² − a·c >= (a + b)²`. The centre is always the first projection's position (the hit point).

```
plane_s = planes[s.plane & 0x7FFFFFFF], negated if bit 31
angle = angle_between_normals3d(plane_s.n, projection.plane.n)        // 0 if bitwise equal, else acos(clamp(dot, -1, 1))

if update_queue and angle > wrap_angle:                               // "deviant" surface: not clipped by this projection
    for each edge: enqueue(edge)                                      // the flood still passes through it
    if angle <= skip_angle and deviant has room: deviant.append(s)
    return

poly = projection.points2d (4 points);  flags = 0;  count = 4
for each edge (first iteration: p1 = 2D(B)):
    p0 = 2D(A)                                                        // (A[i], A[j])
    N = (p1.y - p0.y, p0.x - p1.x);  len = sqrt(N.x² + N.y²)
    if |len| < 0.0001: count = 0
    else:
        N /= len;  dist = N.x*p0.x + N.y*p0.y
        count, poly, flags, clipped = convex_polygon2d_clip_to_plane(count, poly, (N, dist), maximum 12, flags, epsilon 0.0)
        if update_queue and clipped: enqueue(edge)                    // neighbours are reached only across edges the quad actually crosses
    p1 = p0
    stop when count <= 0
if count >= 3 and count <= 1024 - geometry.vertex_count and (s.flags & 0x0B) == 0:     // not two sided, invisible or breakable
    geometry.surface_vertex_counts.append(count)
    for k in 0..count-1, p = poly[k]:
        dx = p.x - points2d[0].x;  dy = p.y - points2d[0].y
        t.u =  (dx * v_axis.y - dy * v_axis.x) * scale                // 0..1 across the quad along forward
        t.v = -((u_axis.y * dx - u_axis.x * dy) * scale)              // 0..1 along left
        pos[i] = p.x;  pos[j] = p.y
        pos[axis] = |plane_s.n[axis]| >= 0.0001 ? ((plane_s.d - plane_s.n[i]*p.x) - plane_s.n[j]*p.y) / plane_s.n[axis] : 0      // back onto the surface's own plane
        if !(flags & (1 << k)):  pos += plane_s.n * 0.00390625        // 1/256, only vertices that are NOT on a surface edge
        geometry.vertices.append(pos, t)
```

`convex_polygon2d_clip_to_plane` `[read]` MCC 0x7AE9D0 (geometry.c), HCEX 0x837FDE60 by name. Inside is `dot(N, p) − dist >= 0`, i.e. left of the directed edge B → A.

```
out = [];  out_flags = 0;  clipped = false;  any_in = any_out = false
prev = poly[count-1];  prev_in = side(prev) >= 0
for i, cur in poly:
    dcur = side(cur);  cur_in = dcur >= 0
    if dcur > 0: any_in = true   elif dcur < 0: any_out = true
    if cur_in != prev_in:
        if len(out) == 12: fail
        clipped = true
        D = prev - cur;  den = N.y*D.y + N.x*D.x
        t = den == 0 ? 0 : clamp(-(dcur / den), 0, 1)
        out_flags |= 1 << len(out);  out.append(cur + D*t)            // a new vertex on the surface edge
    if cur_in:
        if len(out) == 12: fail
        out bit len(out) = in_flags bit i;  out.append(cur)
    prev, prev_in = cur, cur_in
if fail: count = -1 (the caller then drops the surface)
elif !any_in: count = 0
elif !any_out: output = input unchanged
else: count = len(out) >= 3 ? len(out) : 0
```

(With epsilon 0 the function's duplicate-point removal never fires.) The flag bit says "this vertex was created on a surface edge"; such vertices stay exactly on the surface so neighbouring polygons share them, and only untouched quad corners get the 1/256 lift.

### E.4.6 Wrap pass (types with wrap on: scratch, splatter, burn)

`[read]` MCC 0x520BC0 (the part between the `decals.c` asserts at lines 1964 and 2104); the sign of the angle is from the disassembly at 0x5221CF–0x52226F (lost in the decompile). Runs after the first pass when `deviant` is not empty. For painted signs it never runs, and their deviant list is always empty because skip angle = wrap angle.

```
bbox_min = bbox_max = up                                   // box of the projection normals; set for every decal before the first pass, used in E.4.7
while deviant has entries:
    first = first remaining entry;  bunch = [first];  remove it
    for each later remaining entry x:  if angle_between_normals3d(plane(first).n, plane(x).n) <= 40°: bunch.append(x); remove it
    best = none
    for each surface b in bunch, each edge (A, B) of b:
        da = |dot(A, P0.plane.n) - P0.plane.d|;  db = same for B;  lo = min(da, db);  hi = max(da, db)
        if best is none or (best.lo >= lo and best.hi >= hi):  best = (lo, hi, plane(b), A, B)
    axis, len = normalize3d(best.B - best.A)
    if len <= 0: wrapped projection = P0 (error "failed to wrap decal around edge")
    else:
        sn = best.plane.n;  pn = P0.plane.n
        sgn = dot(cross(sn, pn), axis) < 0 ? +1 : -1
        a = sgn * angle_between_normals3d(sn, pn)
        R = matrix4x3_rotation_from_axis_and_angle(axis, sin(a), cos(a))
        position' = R*(O - best.A) + best.A;  forward' = R*forward;  left' = R*left;  up' = R*up
        P1 = decal_projection_create({1, forward', left', up', position'}, extent)        // same extent
        bbox_min = min(bbox_min, up');  bbox_max = max(bbox_max, up')
    for each surface b in bunch:  decal_clip_to_surface(P1, geometry, b, update_queue = false, …)      // always clips, no angle test, no queue growth
```

`O`, `forward`, `left`, `up` are always the first projection's (bunches do not chain). The rotation is the ordinary right-handed axis–angle matrix (`matrix4x3_rotation_from_axis_and_angle` MCC 0x7B2770, HCEX 0x83705790): columns `forward = ((1−x²)c + x², xy(1−c) + zs, zx(1−c) − ys)`, `left = (xy(1−c) − zs, (1−y²)c + y², zy(1−c) + xs)`, `up = (zx(1−c) + ys, zy(1−c) − xs, (1−z²)c + z²)`, applied as `R*v = forward·v.x + left·v.y + up·v.z`. In words: the decal quad is folded about the bunch edge that lies closest to the original decal plane, by the angle between the two planes, and re-clipped on the bunch's surfaces.

### E.4.7 Offsets, uv packing, triangles

```
if geometry has no polygon: return
offset = 0
if (bbox_max - bbox_min) <= 0.5 on all three axes:  offset = normalize3d(bbox_min + bbox_max) * 0.00390625       // without wrapping: n/256
quads = sum over polygons of (count - 1) / 2            (integer division)
for each geometry vertex:
    U = clamp(t.u * (u1 - u0) + u0, 0, 1);   V = clamp(t.v * (v1 - v0) + v0, 0, 1)
    ub = (int)floor(clamp(U * 255, 0, 254) + 0.5);  vb = likewise
    vertex = { position + offset,  texcoord dword = (ub << 16) | (vb << 8) }                                     // decal_vertex, 16 bytes
for each polygon (first vertex b, count n):  for k = 1, 3, 5, … while k + 1 < n:
    emit (b, b+k, b+k+1) and (b, b+k+1, (k + 2 < n) ? b+k+2 : b)                                                // 6 vertices per "quad"
```

So a vertex inside one surface ends up 2/256 world units off it (1/256 along its surface normal + 1/256 along the mean projection normal), a vertex on a surface edge 1/256, and a decal wrapped over normals that differ by more than 0.5 in a component gets no second offset. The offset constant is the MCC global 0xC55190 (0.00390625, read by these two functions only, never written); HCEX has the literal. The triangle list is a fan from the polygon's first vertex plus one degenerate triangle when n is odd. uv is stored in 8 bits per axis and never reaches 255.

### E.4.8 Datum, colour, chain, lists

`decal_insert(vertex_cache_index, collision.location.cluster_index, layer, NONE, permanent)` `[read]` MCC 0x5206E0, HCEX 0x83741420: permanent → datum `flags = 2`, no random call; then `decal_reinsert` (MCC 0x523220, HCEX 0x837413A8) links the datum at the **head** of the list `first_decal_indices[layer][cluster]` (5 layers × 512 clusters). The cluster is the hit point's, not the runtime decal's. The draw walks head → next, so within one (cluster, layer) the most recently created decal draws first.

Datum (`decal_datum`, 56 bytes): `position` = O @8; `creation_time` @20; `sequence_index` @24; `sprite_index` 0 @26; `bitmap_index` @27; `lifetime` @28 = `real(lifetime bounds)` (call 4); `decay_time` @32 = `real(decay bounds)` (call 5); `color` @36; fade byte @40 = 255; `quad_count` @42; `definition_index` @44.

```
i_t = (float)step() * 0.000015259022f * (intensity.upper - intensity.lower) + intensity.lower        // call 6
c_t = (float)step() * 0.000015259022f + 0.0f                                                         // call 7
rgb = rgb_colors_interpolate((flags >> 1) & 3, color_lower, color_upper, c_t)
color = ((int)(i_t*255) & 0xFF) << 24 | ((int)(rgb.r*255) & 0xFF) << 16 | ((int)(rgb.g*255) & 0xFF) << 8 | ((int)(rgb.b*255) & 0xFF)     // truncation
```

`rgb_colors_interpolate` `[read]` MCC 0x4E6DC0, HCEX 0x8377D920 by name: mode bit 0 clear → `lower × (1 − t) + upper × t` per channel. Bit 0 set (hsv): convert both with `real_rgb_color_to_real_hsv_color` (MCC 0x4E6B80: v = max; s = max == 0 ? 0 : (max − min)/max; h = 0 if s == 0, else ((g − b)/Δ, (b − r)/Δ + 2, (r − g)/Δ + 4 for max = r, g, b) / 6, +1 if negative); if `(|h1 − h2| > 0.5) != more_colors` add 1 to the smaller hue; interpolate h, s, v linearly; h −= 1 if above 1; convert back with the six-sector formula (`i = floor(6h)`, `f = 6h − i`, `p = (1−s)v`, `q = (1−sf)v`, `w = (1−(1−f)s)v`; i = 0..5 → (v,w,p), (q,v,p), (p,v,w), (p,q,v), (w,p,v), (v,p,q)); s = 0 → grey v.

Chain: `inherit = flags & 1; definition = next decal in chain`. An inheriting definition recomputes extent and uv rect from its own `map` with the inherited sequence index and radius, then projects and clips again.

Lifetime `[read]` MCC `decals_update` 0x523D10, HCEX 0x83740648 / `decal_update` 0x83740350: the fade byte is reset to 255 each tick; a permanent decal (datum flag bit 1) stops there, so it never fades or expires. Others: `age = ticks × 0.033333335`; deleted when `lifetime > 0` and `age >= lifetime`; while `lifetime − age < decay_time` the fade byte is `(int)(((lifetime − age) / decay_time) × 255)`. Nothing in `decals_update` reads `animation loop frame` / `animation speed`, and `sprite_index` stays 0: decal animation does nothing in this build.

## E.5 Draw

`[read]` MCC `_rasterizer_decals_begin` 0x842880, `_rasterizer_decals_draw` 0x842B50, `rasterizer_decals_batch_add_decal` 0x8433A0, `rasterizer_decals_batch_flush` 0x843760, `_rasterizer_decals_end` 0x842FC0, `set_decal_shader` 0x85B750; HCEX `_rasterizer_decals_begin` 0x83711068, `_draw` 0x83711270.

- **Layer gate**: a layer draws when `drawing_mode` is 0 and (`draw_environment_decals` or layer 3). Pass order is R1 §1.2 (layers 2, 3 before the diffuse texture pass; 0, 1 after it; 4 after water).
- **State** (begin): sampler 0 clamp U/V, linear mag/min/mip; cull CCW (3); alpha blend on; depth test on, func GREATEREQUAL (7), depth write off; fog off. Layer 3: alpha test on, ref 127, stencil mode 4. Other layers: alpha test on with ref 0 when `filthy_decal_fog_hack_enabled` (MCC byte 0xC55199, default 1) and `global_window_parameters.fog.atmospheric_maximum_density == 1.0` (0x5632490), else alpha test off.
- **Depth bias**: `rasterizer_dx9_set_decal_zbias` (MCC 0x83FBD0, HCEX 0x8369D498) sets render state 195 (DEPTHBIAS) to the float 0.000055 (MCC global 0xC5BE6C, 0x3866AFCD) and 175 (SLOPESCALEDEPTHBIAS) to the global 0x56B5F4C, which is uninitialised data with no writer = 0. MCC's state layer turns the depth bias into the D3D11 integer `trunc(value × (2^24 − 1))` = **922** (handler 0x715600, read as disassembly: it is not a function in the database). Positive because depth is reversed. HCEX: `cf_DecalZBiasValue` = −0.000055 (depth not reversed there), slope 0. `_rasterizer_decals_end` resets the bias and, for layer 3, sets stencil mode 2.
- **Vertices**: MCC copies each decal's 6 × quad_count vertices into a 20-byte format (`d3dve_decal`, element table MCC 0xB37F40): position float3 @0; colour B8G8R8A8_UNORM @12; texcoord B8G8R8A8_UNORM @16, so the shader's `va_texcoord.xy` = (ub/255, vb/255). Colour = `datum.color & 0xFFFFFF` with alpha byte `~((fade_byte × color_alpha + 127) >> 8)`. For a placed decal the fade byte is 255: intensity 1.0 → alpha byte 1; intensity 0.5 → 128. Confirms R2's formula.
- **Batches**: consecutive decals in list order share a draw while `framebuffer blend function`, `flags` bit 9, `map` and `bitmap_index` are equal. Per batch: colour write = RGBA for blend functions 1 and 2, RGB otherwise; blend state from the table at MCC 0xB32168/0xB3218C/0xB321B0 (`rasterizer_set_framebuffer_blend_function` 0x840350), read from the image: 0 alpha blend SRCALPHA, INVSRCALPHA, ADD; 1 multiply DESTCOLOR, ZERO, ADD; 2 double multiply DESTCOLOR, SRCCOLOR, ADD; 3 add ONE, ONE, ADD; 4 subtract ONE, ONE, REVSUBTRACT; 5 component min ONE, ONE, MIN; 6 component max ONE, ONE, MAX; 7 alpha-multiply add ONE, INVSRCALPHA, ADD. Texture 0 = `map` bitmap `bitmap_index`; vertex shader 2 (`vsh/decal.vsh`); pixel shader `fx/decal_shader.psh`. A batch whose definition has bit 9 is skipped when MCC 0x5BD6F0 returns false (not read; by the flag's name, the blood setting in remastered mode).
- **Pixel constants** (`set_decal_shader`, verified): c0 = branch selector: function 0 → w; 1, 5 → y; 2 → z; 3, 4, 6 → x; 7 → all zero. c1.x = alpha reference = alpha test enabled ? `ref/255 + 0.001` : 0. `[src]` `decal_shader.psh`, with `tex` the sample, `col` the vertex colour, `f = 1 − col.a`: x: rgb = tex.rgb × col.rgb × f, a = tex.a. y: rgb = lerp(1, (1 − tex.rgb)(1 − col.rgb) + tex.rgb, f), a = lerp(1, tex.a, f). z: rgb = lerp(0.5, (0.5 − max(0, tex.rgb))(1 − col.rgb) + tex.rgb, f), a = lerp(0.5, tex.a, f). w: rgb = tex.rgb × col.rgb, a = tex.a × f. none: rgb = tex.rgb × col.rgb × f, a = tex.a × f. Then `clip(a − alpha_ref)`. `decal.vsh` `[src]` passes world position through view-projection, uv and colour unchanged, and writes a fog flag to `D1` that the pixel shader does not read.
- HCEX draws one decal at a time with the colour in vertex constant 10 and 16-byte vertices; MCC still contains that path (`_rasterizer_decals_draw_unbatched` 0x842CD0) but nothing references it.

## E.6 Kit survey

`[tag]` All 59 kit scenarios; scripts `E/py/survey_decals.py`, `survey_decal_tags.py`. 17 scenarios place decals, 3,735 placements, 100 distinct palette decals (30 of them never placed), no placed decal has a `next decal in chain`.

Placements per scenario: c10 2,061; a10 424; b40 304; d20 218; d40 201; x70 122; a30 117; a50 105; boardingaction 55; c20 46; c40 28; b30 27; beavercreek 8; bloodgulch 8; putput 7; hangemhigh 2; longest 2.

| Family | Tags | Placements | Type | Layer | Blend function | Flags | Bitmap | Radius |
|---|---|---|---|---|---|---|---|---|
| `effects\decals\blood splats\*` | 16 | 2,288 (61%) | scratch | primary | multiply 1,471; component max 817 | none (2,201); `no random rotation` on the "smear" tags (87) | sprites, 2–4 sequences of 1 sprite, one 128×128 bitmap | 0.05 – 0.525 |
| `effects\decals\bullet holes\*` (incl. `grenade char`) | 26 | 1,211 (32%) | scratch 912, burn 299 | primary | double multiply | none | sprites (908: `metal` 4 sequences, `sniper` 1) or plain 2D (`grenade char` 299, `dirt pistol` 4) | 0.025 – 0.1; grenade char 1.0 – 1.25 |
| `levels\*\decals-environment\*` | 58 | 236 (6%) | painted sign | alpha-tested 192, primary 44 | multiply 182, add 44, alpha blend 5, double multiply 5 | bits 3+5+6 (87) or 3+5+6+8 (149) | plain 2D, 1 sequence with no sprite | 0.05 – 0.5 |

Totals: type scratch 3,200, burn 299, painted sign 236, splatter 0. Layer primary 3,543, alpha-tested 192, light/secondary/water 0. Blend multiply 1,653, double multiply 1,216, component max 817, add 44, alpha blend 5. Every placed decal has white `color lower/upper bounds` (equal), so calls 6–7 only matter for intensity; intensity is 1..1 on 3,381 placements, 0.5..1 on 327 (`blood splat small`, `blood splat hunter small`), 0..0 (→ 1..1 by E.3) on 27. `lifetime` 180/`decay` 20 on the effects tags is irrelevant for placed decals. So the common case is **battle dressing, not signage**: 94% of placed decals are wrap types with random rotation and a random sprite; the aligned/snap branch serves the 6% of signs plus 87 smears.

Transcription run (E/py/run_stats.py; every runtime decal of the listed BSPs, definitions postprocessed as in E.3):

| Type (BSPs: a10a–g, boardingaction, b30a/b; 549 runtime decals) | Decals | Built | No structure hit within 1 unit | Hit surface gives no polygon | Used the wrap pass | More than one polygon | Polygons (sum / max per decal) | Internal vertices, max | Surfaces queued, max | Random calls |
|---|---|---|---|---|---|---|---|---|---|---|
| painted sign | 129 | 129 | 0 | 0 | 0 | 26 | 183 / 6 | 24 | 14 | sequence, radius, lifetime, decay, intensity, colour (no rotation call) |
| scratch (bullet holes, blood) | 346 | 340 | 1 | 5 | 39 | 151 | 817 / 42 | 176 | 124 | rotation, sequence, radius, lifetime, decay, intensity, colour |
| burn (`grenade char`, radius 1.0–1.25) | 74 | 72 | 2 | 0 | 72 | 72 | 11,459 / 265 | **1024** | 543 | same as scratch |

Reading it: 457 of 541 hit at t ≈ 0.101 (the 0.1 back-off), the rest farther along the unit segment. In the decals inspected one by one (bloodgulch 8, a30_a 33, the 19 wrapped ones of a10a) the interpolated uv spans 0..1 over each decal's polygons, short of it only where the level geometry ends. The four empty ones in a10a hit a two-sided surface (surface flags = 1): the ray stops there and the surface is refused; the fifth (another a10 BSP) was not looked at. Grenade chars in a10's corridors always wrap; the 12 of a10a cover 1.0 – 2.3 × the quad's own area (each bunch gets a whole folded copy, and bunches overlap in uv) with all vertices within 2 × radius of the hit point, and at least one **reaches the 1024-vertex limit**, after which later surfaces are dropped: the processing order (queue order in pass 1, then bunches in deviant-list order) decides which. Also a game-side limit, not needed in a previewer: all live decals share a vertex buffer of 983,040 bytes = 10,240 quads (assert in `_rasterizer_decal_vertices_lock`, MCC 0x8426F0); a decal that does not fit is not created.

## E.7 Algorithm: to build one placed decal

1. Take a runtime decal as the game rebuilds it at sbsp load from the scenario `decals` (F.1.3; not the stale loose block, whose 16 bytes are little-endian) and its palette definition; apply E.3 to the definition once (defaults, `maximum sprite extent`).
2. `direction` from yaw/pitch (E.1). `seed = bits(x) ^ bits(y) ^ bits(z) ^ 0xDEADC0DE`.
3. Cast the segment `position → position + direction` against front-facing collision surfaces (including two-sided, invisible and breakable ones). No structure hit, or water-layer definition: no decal. Keep hit point `O`, the hit surface, its plane normal `n` (facing the origin).
4. Basis (E.4.2): random angle (call 1) unless bit 3 is set and `dot(direction, n) < −0.0001`.
5. Sequence (call 2), radius (call 3), extent and uv rect (E.4.3).
6. Projection (E.4.4). Flood from the hit surface (E.4.5): clip the quad in 2D against each queued surface whose normal is within the wrap angle of the projection normal; neighbours join across edges the quad crosses and that pass within 1.5 × radius of `O`; surfaces beyond the wrap angle pass the flood on and, if within the skip angle, are kept for step 7.
7. Wrap types only: group the kept surfaces into bunches, fold the projection about each bunch's closest edge and clip the bunch (E.4.6).
8. No polygon: stop. Else lift vertices (E.4.7), quantise uv, fan-triangulate.
9. Calls 4–7 → intensity and colour (E.4.8). Vertex colour = rgb, alpha byte `~((255 × A + 127) >> 8)`.
10. File the decal under (hit cluster, `layer`) at the head of the list; draw per E.5 with texture `map[bitmap_index]`.

## E.8 What a previewer can simplify `[inferred]`

| Simplification | Why it should not show |
|---|---|
| Skip the 1/4096 leaf fix-up of the hit point | moves the origin along the normal only; the in-plane shift is below 0.00025 world units |
| Brute-force ray against all collision surfaces instead of the BSP walk | same nearest front-facing hit; differs only on exact ties at shared edges |
| Keep float uv instead of the 8-bit packing (and the 254 cap) | error is at most 1/510 of the bitmap (1/255 at uv = 1); needed only for bit-exact comparison |
| Fan triangulation without the degenerate triangles | same pixels |
| Ignore per-cluster lists and batching; one list per layer | list order only matters between overlapping decals with alpha blend (5 placements) or alpha-multiply add (0); multiply, double multiply, add, min and max commute |
| Skip calls 4 and 5 **as values** | lifetime and decay are unused for permanent decals, but the generator must still be stepped twice so calls 6–7 match |
| Skip the hsv colour path | no placed kit decal has differing colour bounds |
| Replace the depth bias with any small polygon offset | geometry is already lifted 1/256 – 2/256 off the surface; the bias only protects edge vertices, which sit on the surface |
| Treat the editor-only branches as dead | `game_in_editor()` is constant 0 in the game build |

Not safe to drop:
- **The wrap pass and the multi-surface flood.** Not "painted signs need no wrap" but the reverse: signs never wrap (exact), while 94% of placements are wrap types. Without the flood a decal is cut off at the first collision-surface edge: in the run of E.6, 249 of 541 built decals span more than one collision surface (all grenade chars, 44% of the bullet holes and blood, 20% of the signs). Without the wrap pass the part beyond a fold of more than 40° is lost: every grenade char in a10 and 39 of 340 scratches.
- **The random order and the float32 seed bits.** Rotation, sprite and size of 94% of placements come from the generator; one extra or missing step changes every later value. **Coordinator's correction (F.1):** the game discards the stored `runtime decals` and rebuilds them from the scenario `decals` at every sbsp load, so the seed is the float bits of the position the game recomputes (float32 sequence in F.1.3), not the stored bytes. Build from the scenario decals. The stored bytes agree bit for bit with that sequence in 4,046 of the 4,158 loose entries that are still current, and the loose block is stale besides (F.1.5).
- **The 2D drop-axis projection.** Projecting along the normal instead gives different uv on every surface that is not coplanar with the hit surface.
- **The postprocess** (E.3): `maximum sprite extent` sets the size of every sprite decal, and the stored 16.0 is not the computed value: `[tag]` computed per sheet it is 23 pixels for `bullet holes\bitmaps\metal`, 40 for `blood splat`, 38 for `blood splat grunt`, 34 and 36 for the hunter and elite sheets, 9 for `plasma burn`, 29 – 65 for the smears. Using 16 would draw those decals 1.4 – 4 times too large (0.56 times for `plasma burn`).

## E.9 MCC against HCEX

| Topic | Same | Different |
|---|---|---|
| `decal_new`, runtime decal decode, seed, ray flags | yes | — |
| `decal_new_from_collision` | call sequence and constants seen in the disassembly's callees | HCEX body not decompiled; HCEX calls `hcex_init_decal` (0x836822E0, a hook for the remastered renderer) first |
| `decal_clip_to_surface`, projection, sprite bounds, insert, update | yes | MCC's `decal_vertex_internal` is 24 bytes (extra "on edge" byte @20) and its `decal_geometry` also records each polygon's surface index; both are read only by `render_debug_decals` (MCC 0x523FC0) |
| Surface offset | 1/256 | global in MCC (0xC55190), literal in HCEX |
| Draw | states, blend table, shader selection | MCC batches with colour per vertex (20 bytes); HCEX per decal with constant 10 (16 bytes). Depth bias +0.000055 (reversed depth) vs −0.000055 |

## E.10 Notes outside this item

- Editor-only branches in the game binary, all gated by `game_in_editor()` (MCC 0x531B70, HCEX 0x83737480): incremental sequence counter (MCC 0x52169F in `decal_new_from_collision`), snap-to-axis forcing bit 3 (in `decal_definition_postprocess` 0x51F6E0), and the `!editor_geometry` assert (decals.c 1642): the game build cannot take Sapien's `decal_editor_geometry` path. Nothing in the decal functions read here writes `runtime decals` or the cluster ranges, in either build.
- Callers of `decal_new` in MCC: `structure_decals_create_for_cluster` 0x8946A0, `structure_decals_recreate_for_pvs` 0x894790 and one effects function (0x524E40, not read).

## E — Closed from the R1/R2 open-question lists

- **R2 §13 #7** (`decal_new_from_collision` arithmetic: basis, clip, wrap walk, vertex packing): E.4, E.5.
- **R2 §13 #4** (`vectors3d_from_euler_angles3d` convention): `[read]` HCEX 0x836FD498 = `matrix4x3_rotation_from_angles(yaw, pitch, roll)` (HCEX 0x83705908, MCC 0x7B25F0; MCC `object_types_place_all` calls it directly at 0x7FEB4B, the wrapper being inlined there) then forward and up are taken from the matrix. With cy, sy, cp, sp, cr, sr the cosines and sines of yaw, pitch, roll: `forward = (cy·cp, sy·cr − sp·sr·cy, sp·cr·cy + sy·sr)`, `left = (−sy·cp, sp·sr·sy + cy·cr, cy·sr − sp·cr·sy)`, `up = (−sp, −cp·sr, cp·cr)`. Identical in both builds.
- **R1 §13 #7** (decal vertex build and per-layer blend): E.4.7, E.5 (the runtime/scenario relation was closed by R2).
- R2 §5.2 table rows corrected: the "editor incrementing counter" and "snap to axis without no-random-rotation" never apply in the game build; the sprite is always sprite 0 of a random **sequence**; the cluster is the hit point's; R2's "clipping up to 1024 vertices" is 1024 internal vertices and 12 per polygon.

## E — Still open

| Question | What was tried |
|---|---|
| Pixel-exact agreement with the game | Not tested: no running game here. The transcription is consistent (uv spans 0..1, windings, wrap bunches) on 5 kit levels (12 BSPs) but was not compared with engine output |
| Exact `t` of the BSP ray walk on ties (ray through a shared edge or vertex) | `collision_bsp_test_vector_recursive` (MCC 0x8156C0) not read; the brute-force stand-in picks the lowest t |
| Effective depth-bias size | The D3D11 integer (922) is read; the depth-buffer format, which fixes the unit, was not looked up |
| Who builds `runtime decals` and the cluster ranges (R2 §13 #3) | Closed by the coordinator: F.1 (the sbsp postprocess, which is not among the decal functions read here) |
| `game_in_editor` identity | Named from its use (two SAPIEN-flag branches); it is a `return 0` stub with 46 callers, so identical-code folding with another always-false function cannot be excluded |

## E — Functions named this round (MCC database)

HCEX name = matched by structure, constants, asserts or call position against the HCEX function given; descriptive = my name.

| Name | MCC | HCEX | Kind |
|---|---|---|---|
| `decal_definition_postprocess` | 0x51F6E0 | — | descriptive |
| `decals_update` (with `decal_update` inlined) | 0x523D10 | 0x83740648 | HCEX |
| `render_debug_decals` | 0x523FC0 | 0x837413A0 (empty in release) | HCEX, by behaviour |
| `decal_reinsert` | 0x523220 | 0x837413A8 | HCEX |
| `decal_set_first_decal_index` / `decal_get_first_decal_index` | 0x523290 / 0x520660 | 0x83740198 / 0x83740850 | HCEX |
| `project_point3d`, `projection_from_vector3d`, `projection_sign_from_vector3d` | 0x523EA0, 0x523F10, 0x523F70 | 0x836FBF78, 0x836FBEF8, 0x836FBF48 | HCEX |
| `perpendicular3d`, `angle_between_normals3d`, `normalize3d` | 0x7B7C80, 0x7B5150, 0x480500 | 0x836FC4C0, 0x836FC3E8, by name | HCEX |
| `matrix4x3_rotation_from_axis_and_angle`, `matrix4x3_rotation_from_angles` | 0x7B2770, 0x7B25F0 | 0x83705790, 0x83705908 | HCEX |
| `matrix4x3_transform_point`, `matrix4x3_transform_normal` | 0x7B3020, 0x7B2EB0 | by call position | HCEX |
| `get_global_local_random_seed_address` | 0x7B4800 | 0x83722E18 | HCEX |
| `fast_vector_intersects_sphere`, `convex_polygon2d_clip_to_plane` | 0x7B6A10, 0x7AE9D0 | 0x836FDDE0, 0x837FDE60 | HCEX |
| `rgb_colors_interpolate`, `real_rgb_color_to_real_hsv_color` | 0x4E6DC0, 0x4E6B80 | 0x8377D920, 0x8377D488 | HCEX |
| `collision_test_vector`, `collision_bsp_test_vector` | 0x81EE60, 0x8155D0 | 0x83773188, 0x837E22D0 | HCEX |
| `vector3d_from_euler_angles2d` | 0x7BCB00 | 0x836FD4F8 | HCEX |
| `global_collision_bsp_get` | 0x870340 | — | descriptive |
| `game_in_editor` | 0x531B70 | 0x83737480 | HCEX name, from use (see Still open) |
| `set_decal_shader`, `rasterizer_set_framebuffer_blend_function` | 0x85B750, 0x840350 | 0x836A18C8, by call position | HCEX |
| `_rasterizer_decals_end` | 0x842FC0 | 0x83711518 | HCEX |
| `_rasterizer_decal_vertices_new` / `_lock` / `_unlock` / `_delete` | 0x842800, 0x8426F0, 0x842870, 0x842680 | 0x83710FD0, 0x83710FE0, 0x83711040, 0x83711058 | HCEX |
| `rasterizer_decal_vertices_new` / `_lock` / `_unlock` / `_delete` (thunks) | 0x834040, 0x834030, 0x834050, 0x834020 | 0x836A60B8, 0x836A60C0, 0x836A60C8, 0x836A60D0 | HCEX |
| `rasterizer_decals_batch_add_decal`, `rasterizer_decals_batch_flush`, `rasterizer_decals_batch_begin` | 0x8433A0, 0x843760, 0x843560 | — | descriptive |
| `_rasterizer_decals_draw_unbatched` | 0x842CD0 | body of 0x83711270 | descriptive |

41 renames. `rasterizer_dx9_set_decal_zbias` (0x83FBD0) was named by another researcher during the round; used here, not renamed by me.

---

# F. Who builds the runtime decals; small closures; cross-checks

Coordinator's section. Item 8 (first half) and item 10. `MCC` = `haloce_mcc_tag_test.exe`, `TOOL` = `haloce_mcc_tool.exe`, `SAP` = `haloce_mcc_sapien.exe`. Scratch: `/private/tmp/claude-501/s/040677744439/scratchpad/r3-ce/me/` (disassembly dumps, the survey scripts `decal_survey.py`, `decal_rules.py`, `decal_order.py`, `decal_table.py`, `decal_bits.py`, and `pescan.py`).

## F.1 Placed decals from loose tags (item 8, R2 §13 #3): closed

**The game rebuilds `runtime decals` and the cluster ranges itself, every time a structure BSP is loaded.** What the loose sbsp stores is thrown away first. Round 2's "nothing in tag_test rebuilds them" was wrong for a mechanical reason: the code sits in a stretch of the binary that the database does not define as a function, and round 2's operand scan walked functions only.

### F.1.1 Where

| Build | Address | What | Evidence |
|---|---|---|---|
| MCC | 0x8906F0 – 0x890DD9 | Postprocess proc of tag group `scenario_structure_bsp` (group record at 0xC5FEF8: tag, parent −1, version 5, proc 0x8906F0, block definition 0xC5FEB8). Source file `structures\structure_bsp_definitions.c` (assert strings). Not a function in the database (two 7-byte fragments `sub_8907B6`, `sub_890B90` are); read as disassembly | `[read]` |
| MCC | 0x890F60 | `qsort` comparator (asserts `sort_structure_bsp`, line 277). Named `structure_bsp_sort_scenario_decals_compare` this round | `[read]` decompile |
| TOOL | 0x48E8D0 (group record 0x9CE0B0), comparator 0x48E5C0 | Same code, same constants, same order of steps. **No editor test at all**; the asserts are gated by a global (0x9CC524) | `[read]` disassembly 0x48EBB1–0x48EFE0 |
| SAP | 0x56C2E0 (group record 0xA08E90) | Same postprocess **without** the decal part: after the fog-plane loop it goes straight to the background-sound count. No operand 0x258 or 0x3A8, no `qsort`, no cluster reset | `[read]` disassembly 0x56C2E0–0x56C88B |

Negative for Sapien, method: the three assert strings of the decal part (`current_cluster_index==last_cluster_index…`, `sort_structure_bsp`, `new_index==next_index`) have one code reference each in tag_test, tool and guerilla and **do not exist** in `haloce_mcc_sapien.exe` (byte search of the executable); the file string `structure_bsp_definitions.c` has 9 code references in Sapien against 14 (tool) and 16 (tag_test); and the postprocess body was read. Sapien's `structure_runtime_decals.c` has three referenced sites only (two initialisers and 0x5AFEA0, which sets a flag in `structure_decals_globals`). How Sapien shows decals while editing was not read (R2 §13 #16 stays open).

### F.1.2 The postprocess, in order

`bool scenario_structure_bsp_postprocess(tag_index, bool arg2)`. `arg2 != 0` → only step 7 runs (the same "skip" convention as the `light` block proc in F.2 and `shader_postprocess` in C.1.2; who passes non-zero was not traced). Otherwise `[read]` MCC:

| # | Step | Fields |
|---|---|---|
| 1 | Each `collision materials` element (sbsp +164, 20 bytes): word +18 = the shader's `material type` (shader +34), or −1 with no shader | Collision only |
| 2 | With a global scenario (MCC 0x56B4E90): this sbsp's index in `scenario.structure bsps` (`scenario_structure_bsp_reference_index_from_tag` 0x871210; assert `reference_index != NONE`), then MCC 0x4C6F60 (also called from the AI code, 0x4CC720; not read) | |
| 3 | `detail objects` (sbsp +588): an element is added if the block is empty. Its valid byte (+48) = a scenario is loaded **and** its `detail object collection palette` (scenario +960) is non-empty **and** cells, instances and counts are all non-empty. Valid → MCC 0x88E240(scenario, element) (not read). Not valid but any of the three non-empty → all three are emptied, with the error "invalid detail object data in structure…" | R2 §4.1's run-time byte. A level with detail data and an empty palette loses the data at load |
| 4 | Each `fog planes` element (sbsp +376, 32 bytes): word +2 = −1; if `front region` → `fog regions[r].fog palette` (+36) → `fog palette[p].fog` (+44) names a fog with flag `is water` → word +2 = 28 (material type `water`) | Collision/effects only |
| 5 | **Decals**, only `if (!game_in_editor())` (MCC 0x531B70, a `return 0` stub in this build; absent in TOOL) | F.1.3 |
| 6 | Count of clusters with `background sound` −1 → a warning | |
| 7 | sbsp +620 = pointer to `collision bsp[0]` | |

### F.1.3 The decal rule

```
for each cluster c:  c.first_decal (word +12) = −1 ;  c.decal_count (word +14) = 0
tag_block_resize(sbsp.runtime decals (+600), 0)                       // stored entries discarded
scenario = global scenario ;  if none, or scenario.decals (+936) is empty: done
qsort(scenario.decals, count, 16, compare)                            // sorts the scenario's own block, in memory
last = −1 ;  touched = 512 clear bits ;  next = 0
for each scenario decal d, in sorted order:
    if d.decal type (short @0) == −1: skip
    if scenario.decal palette (+948, 16 bytes)[d.decal type] has no tag: skip
    dir = vector3d_from_euler_angles2d(yaw, pitch)
    p   = d.position − 0.1 × dir
    leaf = bsp3d_test_point(sbsp.collision bsp[0], node 0, p)
    cluster = (leaf == −1) ? −1 : sbsp.leaves (+224, 16 bytes)[leaf].cluster (short @8)
    assert cluster == last || (cluster != −1 && !touched[cluster])
    if cluster != −1:
        i = tag_block_add_element(runtime decals) ;  assert i == next
        if clusters[cluster].first_decal == −1: clusters[cluster].first_decal = i
        clusters[cluster].decal_count += 1
        runtime[i].position      = p                 (float3 @0)
        runtime[i].palette index = low byte of d.decal type   (byte @12; @13 stays 0)
        runtime[i].yaw, .pitch   = d.yaw, d.pitch    (signed bytes @14, @15)
        touched[cluster] = 1 ;  next += 1
    last = cluster
```

| Piece | Exact form | Source |
|---|---|---|
| Angles | `yaw = float(int8) × 0.02473695` (π/127), `pitch = float(int8) × 0.012368475` (π/254) | `[read]` MCC constants 0xA9A478, 0xB2F530 |
| Direction | `(cos yaw · cos pitch, sin yaw · cos pitch, sin pitch)` | `[read]` `vector3d_from_euler_angles2d` MCC 0x7BCB00 |
| Offset | 0.1 world units against the direction | `[read]` MCC constant 0xA2BC9C |
| Leaf lookup | `bsp3d_test_point` MCC 0x814480: from node 0, `child = (dot(plane.n, p) − plane.d >= 0) ? node.front (+8) : node.back (+4)` with `bsp3d nodes` 12 bytes and `planes` 16 bytes of `collision bsp[0]` (sbsp +176); repeat while `child >= 0`; −1 = outside; otherwise leaf = `child & 0x7FFFFFFF` | `[read]` |
| Comparator | `cluster(a) − cluster(b)`, each from the pulled-back point as above, −1 when outside: ascending by cluster, outside ones first | `[read]` MCC 0x890F60 |
| Order inside a cluster | Whatever the CRT `qsort` (not stable) leaves. Not scenario order `[tag]` (a30_a: scenario indices 30, 32, 31, 27, 29, 28, 24, 26, 25 …) | `[read]` call, `[tag]` |
| Limits | 6,144 runtime decals per structure (`MAXIMUM_DECALS_PER_STRUCTURE`; past it `tag_block_add_element` returns −1 and the assert fires), 65,536 scenario decals, 128 palette entries, 512 clusters in the touched set | `[tag]` definitions, `[read]` |
| Membership | The **pulled-back** point must lie in a leaf of this BSP. The original position is not tested. A decal inside several BSPs is built in each | `[read]`, `[tag]` below |

Consumers are unchanged from R2 §5.2: `structure_decals_update` walks `clusters[c].first_decal, decal_count` and calls `decal_new(palette[index], runtime.position, direction(yaw, pitch), 1.0, permanent, −1)`; the ray starts at the pulled-back point and is one unit long (E.2).

**The seed.** `decal_new` seeds the generator from the float bits of the runtime position (E.2), and that position is the one computed above, so the arithmetic matters to the last bit `[read]` MCC 0x890A5C–0x890AFF and 0x7BCB00, all scalar SSE:

```
yaw_f   = fl32( float(yaw byte)   × 0.024736950173974037f )
pitch_f = fl32( float(pitch byte) × 0.012368475086987019f )
cp = fl32(cos(double(pitch_f))) ;  cy = fl32(cos(double(yaw_f)))
sy = fl32(sin(double(yaw_f)))   ;  sp = fl32(sin(double(pitch_f)))
dir = ( fl32(cy × cp), fl32(sy × cp), sp )
p.k = fl32( position.k − fl32(dir.k × 0.1f) )            k = x, y, z
```

`[tag]` check of that transcription (`decal_bits.py`, float32 emulated, libm `cos`/`sin` standing in for the game's): of the 4,158 loose runtime decals that still correspond to a scenario decal, 4,046 are **bit-identical** to it; the other 112 differ in the last one or two bits of one component (the examples are all small z values in a10a). The loose values were written by some earlier tool build; which arithmetic that build used is not known. That the 112 come out differently in MCC than in the loose tag is `[inferred]` from the read instruction sequence, not observed.

### F.1.4 When it runs, and what the scenario holds by then

- `scenario_load` `[read]` MCC 0x8713C0: `tag_load('scnr')`, which runs `scenario_postprocess` (child scenarios merged, R2 §1.8); `global_scenario = tag_get(…)`; then `scenario_switch_structure_bsp(0)` (MCC 0x871F00), which loads the sbsp tag and so runs the postprocess above.
- The scenario's `structure bsp` reference has definition flag 2 `[tag]` (`definitions/haloce_mcc/scenario.json`), i.e. it is not loaded together with the scenario; the switch function loads it (and unloads the previous one). So the rebuild always sees the global scenario, already merged: **child-scenario decals are included at run time** (d40 gets x70's 122).
- Every BSP switch rebuilds for the new BSP and re-sorts the scenario's block for it.
- TOOL runs the same code whenever it loads an sbsp with a scenario loaded (cache build included), without an editor test. That is how the loose sbsps came to carry sorted runtime decals `[inferred]`: a tool run that saved the sbsp afterwards. Which tool verbs save it was not traced.

### F.1.5 Kit evidence `[tag]`

All 59 scenarios and their 96 sbsps; 17 scenarios have decals.

| Fact | Count |
|---|---|
| Loose runtime decals sorted ascending by the cluster of their stored position | all 55 sbsps that have any, including the 43 whose cluster ranges are zero |
| sbsps whose cluster ranges are filled (unused clusters `first = −1`); in each, every range's cluster equals the cluster of the leaf of every entry in it | 12 |
| sbsps whose clusters all hold (0, 0) | 43 |
| Byte @13 | 0 in every entry |
| Stored position against `position − 0.1 × direction` | ≤ 5 × 10⁻⁶; bit-identical in 4,046 of 4,158 |
| Membership by the pulled-back point | boardingaction decal 29: original point outside the BSP, pulled-back point inside, entry present; d40b, d40f, d40h: the reverse, entry absent |
| Scenario decals lying in more than one BSP (built in each) | 1,446 (c10 943, d40 191, a10 144, child x70 122, d20 43, c20 3) |
| Scenario decals in no BSP of their level | 62 (a10 36, c10 20, c20 3, beavercreek 2, a30 1) |
| **Loose entries that match no current scenario decal (stale)**, matching on palette index, both angle bytes and place, children merged | 218 of 4,376 (a10 108, d40 64, b40 27, c10 19); 206 if the palette index is ignored (12 entries sit where a decal of another type now is) |
| **(decal, BSP) pairs the rule yields that the loose block lacks** | 979 of 5,133 (c10 303, child x70 244, d40 209, a10 169, a50 35, b40 14, c40 5); 967 if the palette index is ignored; none of child x70's 122 decals is in any d40 sbsp |

Scenario decal counts (palette size): a10 424 (37), a30 117 (3), a50 105 (41), b30 27 (2), b40 304 (41), c10 2,061 (26), c20 46 (3), c40 28 (3), d20 218 (13), d40 201 (21) plus child x70 122 (3), beavercreek 8, bloodgulch 8, boardingaction 55 (14), hangemhigh 2, longest 2, putput 7.

### F.1.6 What the previewer does

1. Merge child scenarios (R2 §1.8). Take `scenario.decals`.
2. For the BSP on show, apply F.1.3: palette check, direction, pulled-back point (float32 as given), leaf test, cluster. Cluster order and ranges matter only for which decals a cluster-culling renderer creates; a previewer that draws everything needs just the list.
3. Feed each to `decal_new` as in E.7, with `position` = the pulled-back point and the same yaw and pitch bytes.
4. Ignore the loose `runtime decals` and the cluster pad: they are a stale cache (218 dead entries, 979 missing).

This **replaces** two earlier recommendations: R2 §5.1 ("build from the scenario decals or from all runtime decals") and E.8 ("build from the sbsp runtime decals: their bytes are the seed"). The seed is the float bits of the position the game recomputes; the stored bytes agree with it in 97% of the entries that are still current.

Draw order inside one cluster and layer follows creation order, which follows the unstable sort; reproducing it would need the CRT's `qsort`. Not attempted; it can only matter where two placed decals of one layer overlap `[inferred]`.

## F.2 `light` tag values computed at load (R2 §13 #10): closed

`[read]` MCC 0x7F83C0, the per-element proc of the `light` block (block definition 0xC4ED1C, +36); the `light` group itself has no postprocess proc (group record 0xC4ED58). Not a function in the database; read as disassembly. `arg2 != 0` → nothing.

| Field (offset) | Rule |
|---|---|
| `radius` (4) | 0 → 1.0 |
| `cutoff angle` (20), `falloff angle` (16) | cutoff < 0.0001 → both = π. Then cutoff > π → π; falloff > π → π; falloff > cutoff → falloff = 0 |
| `radius modifier` (8, 12) | both < 0.0001 → (1, 1) |
| pad +36 | 2.0 |
| `color lower bound`, `color upper bound` rgb (60…, 76…) | all six < 0.0001 → both white. Then the lower bound's a, r, g, b are clamped to [0, 1] (the upper bound is not) |
| `yaw period` (144), `roll period` (152), `pitch period` (160) | 0 → 1 (`texture animation period` (120) is not defaulted) |
| pad +28, +32, +40 | falloff < π: +28 = cos(falloff), +32 = cos(cutoff), +40 = sin(cutoff). Otherwise +28 = +32 = −1 and +40 is left alone |
| `duration` (244) | × 30 (seconds → ticks) |

So in R2 §2.8 `p` = cos(falloff angle) and `q` = cos(cutoff angle), with `p = −1` (no cone) when the falloff angle is π or was defaulted to it.

## F.3 `set_effect_ambient` (R1 §13 #14): closed

`[read]` MCC 0x5CEE40. Zeroes three globals (0x5632590, …94, …98). They become `min(v, 0.75)` each only when all hold: the argument byte is set; MCC 0x5CDF40 (not read) yields a `weapon_hud_interface` tag for the window's player together with a float `x`; that tag has a `screen effect` element (+172, 184 bytes); the player is zoomed or the element's flags (+4) lack `only when zoomed`; its mask exists (tag index +36 full screen, +52 split screen); its flags at +140 have bit 1 `connect to flashlight`. Then `v = clamp01(x) × intensity (+144) × clamp01(script source value (+142))`. That `x` is the flashlight/night-vision amount is `[inferred]` from the flag name. An ambient boost tied to the player's weapon HUD; zero at rest. No use to a level preview.

## F.4 Cross-checks made on the other sections

| Claim | Check | Result |
|---|---|---|
| C.2.2: the specular-lightmap pass's pixel constants are zeroed before upload | Disassembly MCC 0x84E0DF–0x84E17A read again by me: brightness, perpendicular and parallel colour and the multiplier are stored to a 64-byte stack block; `csmemset(block, 0, 0x40)` (MCC 0x5083E0, a checked `memset`) follows the last store; then `rasterizer_dx11_set_pixel_shader_constants(0, block, 3)` | Confirmed `[read]` |
| D.3 and E (R2 §13 #4): Euler angles → forward/left/up | Read independently by two researchers (D: HCEX 0x836FD498 → 0x83705908, MCC 0x7BE560 → 0x7B25F0; E: the same matrix function and MCC's inlined call at 0x7FEB4B); I multiplied out `Rx(roll) · Ry(−pitch) · Rz(yaw) · (1,0,0)` | Both give the same three vectors; the matrix form reproduces `forward` |
| E.10: `game_in_editor` is a `return 0` stub in tag_test | The decal rebuild's gate (MCC 0x89094C) calls it; TOOL has no gate; SAP lacks the code | Consistent with an always-false function |
| A, head start: "fog screen needs one window" | A read the test as `render_target == 1` and `window_index <= 3` | My reading of 0x84AEC0 was wrong; A's stands |

## F.5 Functions named by the coordinator (MCC database)

| Name | MCC | Kind |
|---|---|---|
| `structure_bsp_sort_scenario_decals_compare` | 0x890F60 | descriptive (assert string `sort_structure_bsp`) |
| `bsp3d_test_point` | 0x814480 | descriptive |
| `global_scenario_try_and_get` | 0x8703B0 | descriptive |
| `scenario_load` | 0x8713C0 | descriptive |
| `scenario_switch_structure_bsp` | 0x871F00 | HCEX name (R1 §10 read HCEX 0x83703AA0; matched by behaviour and the `global_scenario` assert in `scenario.c`, not re-compared this round) |
| `scenario_structure_bsp_reference_index_from_tag` | 0x871210 | descriptive |
| `tag_block_resize` | 0x8AD210 | descriptive (asserts `block->count>=0`, `element_count>=0`, `tag_groups.c`) |
| `tag_block_add_element` | 0x8AC040 | descriptive (`tag_groups.c`) |

Not nameable because the database has no function there (left untouched, as instructed): the sbsp postprocess 0x8906F0, the `light` block proc 0x7F83C0, and the three bodies D lists (`wind_update` 0x873E30, the `point_physics` postprocess 0x825DF0, the model postprocess 0x7D9E60). Anyone scanning this database by function must add these ranges by hand.
