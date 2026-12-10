# Halo CE (MCC): level preview digest

Planning input, 2026-12-09. Condenses `1-ce-level.md` (1-ce), `2-ce-placed.md` (2-ce), `3-ce-carryover.md` (3-ce) and the Halo CE parts of `00-baboon-current-state.md` (00), `01-engine-inventory.md` (01), `02-kit-census.md` (02), `03-graphics-backend.md` (03).

- Where rounds disagree, round 3 wins (section 7).
- "MCC" is the tag build, `haloce_mcc_tag_test.exe`. The shipped game was not opened and **nothing was compared with a running game** (3-ce §0, §4).
- Facts are read in that build or seen in kit tags unless marked *[inferred]*, *[HCEX only]* (read in the Xbox 360 build only) or *[not read]*. *[digest]* = checked in Baboon's source for this file.
- senv, sotr, schi, scex, swat, sgla = `shader_environment`, `shader_transparent_generic`, `_chicago`, `_chicago_extended`, `_water`, `_glass`.

## 1. What a level is made of

Pass numbers are section 2's; shader files are in section 4.

| Element | Source tags and fields | Loose tags | How it draws | Ref |
|---|---|---|---|---|
| Structure, opaque | `sbsp.lightmaps[]/materials[]` (`shader`, `shader permutation`, `surfaces`, `surface count`, `uncompressed vertices`); root `surfaces` | Ready; vertex buffers built from the blob (section 5) | Lightmap → material in tag order, one draw per material per pass. Only senv is opaque (11,538 of 16,406 materials); 89% of those add a cube reflection. Breakable surfaces draw unbroken *[inferred]* | 1-ce §2; 3-ce §C.2.7 |
| Lightmaps | `sbsp.lightmap bitmaps`; `lightmaps[i].bitmap`; lightmap vertex (incident radiosity, uv) | Ready: `r5g6b5`, no mips. Each sbsp has a `bitmap = −1` element for unlit materials | Texel × `material color` × bump attenuation; no scale, gamma or HDR | 1-ce §3 |
| Sky | `scenario.skies[]` → `sky` (`model`, `animations`, `lights`) by `clusters[c].sky` of the camera's cluster | Ready; 6 of 37 have no model | First: scaled 1/1024 about the camera, depth off, model path, white light, no fog | 1-ce §4; 3-ce §A.2.7 |
| Atmospheric fog | `sky` `outdoor fog *` (sky visible) or `indoor fog *`: `color`, `maximum density`, `start distance`, `opaque distance` | Ready | Clear colour, `z_far`, c6–c9. Opaque structure: pass 15. Elsewhere **no fog colour and no fixed-function fog**: transparents fade by `F = (1 − Af)(1 − Pf)` toward their blend's neutral value; objects take atmospheric fog once per object, planar fog per vertex | 1-ce §5; 3-ce §A.2 |
| Planar fog | `clusters[c].fog` → `fog planes` or `fog regions` → `fog palette[].fog` → `fog` (`color`, `maximum density`, `opaque distance`, `opaque depth`) | Ready; 28 sbsps | Same constants and pass | 1-ce §5.2 |
| Fog screen | `fog` block at +132 (`layer count`, distance and density gradients, `start distance from fog plane`, `color`, `map`, wind) | Ready; 11 of 18 fog tags | Pass 22 while the eye is below `start distance from fog plane`: up to 4 full-screen layers of `map`, **additive**, scaled by a depth ramp. One pass over a readable depth buffer matches it *[inferred]* | 3-ce §A.1 |
| sotr, schi, scex | The same materials (`−1` element) with `centroid`, `plane`, `flags` | Ready | `decal`-flagged shaders (778 of 3,040 sotr materials) draw at submission in pass 14, unsorted, depth-biased; the rest sort. On structure: no function sources, lighting unused, `alpha-tested` dead. 84% of sotr materials are one additive 2D map × `F` | 1-ce §8; 3-ce §C.1 |
| Water | swat `flags`, `base map`, `reflection map`, `ripple maps`, `ripples`; material `plane` | Ready; 26 materials, 9 sbsps | Up to three passes: reflection brightness into destination alpha, base map × background, reflection added. Ripples: a 128² mipped target rebuilt once a frame from the first water shader drawn. No lightmap or lighting. Pass 18; writes depth | 3-ce §B.2 |
| Glass | sgla tint, `reflection type`, `reflection map`, `bump map`, `diffuse map`; 766 of 883 materials in lit lightmaps | Ready | Tint × background, reflection added, diffuse blended; diffuse is lit by the lightmap plus the material's lighting block. `reflection type` 2 (8 materials) samples the mirror view and **draws nothing without one**. Decal glass (119) draws at pass 14 | 3-ce §B.3 |
| Detail objects | `sbsp.detail objects[0]`; `scenario.detail object collection palette` | Ready; 4 of 96 sbsps, up to 108,624 instances | Pass 20; at most 27 cells near the camera | 2-ce §4 |
| Decals | `scenario.decals` (`decal type`, `yaw`, `pitch`, `position`), `decal palette` → `decal` | **Rebuild, as the game does** at every sbsp load; the loose `runtime decals` are discarded and stale (218 dead, 979 missing). Geometry is generated per decal | Passes 9, 11, 19 by `decal.layer` | 3-ce §F.1, §E |
| Placed objects | `scenery`, `bipeds`, `vehicles`, `equipment`, `weapons`, `machines`, `controls`, `light fixtures`, `sound scenery`, palettes, `object names`, `device groups` | Ready after the child merge (section 3) | Pass 3; transparents queue; top level of detail forced | 2-ce §1, §9 |
| Object lighting | Lightmap texel, base-map mip, normal and radiosity under the object; else sbsp `default ambient color …`; else a global constant | **Compute** (section 5). Sky radiosity and light fields have no run-time reader | c15–c25, reflection tint, shadow vector and colour | 2-ce §2 |
| Object shadows | Object `flags` (`does not cast shadow`, `cast shadow by default`) | Compute | Pass 7: 128² map per caster, blurred, multiplied onto structure. Only bipeds, vehicles, weapons and non-placed items cast | 2-ce §3 |
| Dynamic lights | `light` tags on objects and effects, flag `dynamic`; no scenario light block | Ready | Pass 8 additive diffuse; pass 12 specular *[not read]* | 2-ce §6.2 |
| Lens flares | Object lights; `sbsp.lens flares` + `lens flare markers` per cluster; `sky.lights[].lens flare` | Ready; markers in 55 sbsps | Occlusion at 6, draw at 23 | 2-ce §6.3–6.4 |
| Weather | `clusters[c].weather` or the fog region's `weather palette` → `sbsp.weather palette[]`; `weather polyhedra` | Ready; 10 sbsps, 4 systems | A box of particles wrapping around the camera, uniformly random (`density × w³`, pool of 512): a still needs no simulation. Sprites join the sorted transparents | 3-ce §D.1 |
| Mirrors | `clusters[c].mirrors`; senv `dynamic mirror`; sgla `reflection type` 2 | Ready; 5 sbsps, all floors | **On by default** (one window): the scene drawn first from the mirrored camera into a second target, clipped at the mirror | 3-ce §D.5 |
| Colour correction | `scenario.flags` bit 2 | Set by no kit scenario | Passthrough blit. No bloom, tone map or gamma | 1-ce §7 |

## 2. The frame

MCC depth is reversed: clear 0, test GREATEREQUAL. Order from `render_window` (1-ce §1.2) as round 3 amends it. "Today" = Baboon's CE object pipeline (00 §3.2–3.3, §6).

| # | Stage | State that matters | Today |
|---|---|---|---|
| 0 | Visibility; clear to the atmospheric fog colour | | New |
| M | Mirror view, if a mirror is in view | Whole scene, mirrored camera | New |
| 1 | Sky | Depth test off | New |
| 3 | Objects, opaque | Depth write | Have for one object |
| 5 | Structure lightmaps | Depth GE **and write** (the only opaque structure depth write); no blend; `clip` on bump alpha when `alpha-tested` | New |
| 6 | Lens flare occlusion tests | | Have |
| 7 | Object shadows onto structure | ZERO, INVSRCCOLOR; depth EQUAL; stencil | New |
| 8 | Dynamic lights, diffuse | ONE, ONE; depth EQUAL | New |
| 9 | Decal layers 2, 3 | No depth write; depth bias | New |
| 10 | Structure diffuse texture | DESTCOLOR, ZERO; depth EQUAL; alpha kept as the reflection mask | New |
| 11 | Decal layers 0, 1 | | New |
| 12 | Dynamic specular. The specular lightmap pass is **inert in MCC** | DESTALPHA, ONE; depth EQUAL | New |
| 13 | Reflection mask (alpha × lightmap luminance), mirror reflection, cube reflection | Alpha-only, then DESTALPHA, ONE | New |
| 14 | Transparent structure: decal-flagged shaders and `draw before fog` water (colour only) draw now; the rest queue | Depth GE, no write | Queue exists |
| 15 | Fog on opaque structure (it also covers decal layers 0–3) | ONE, INVSRCALPHA; depth EQUAL | New |
| 17 | Weather and effect sprites are built and queued | | Effects have; weather new |
| 18 | Sort all queued groups; draw "draw before water" shaders, then water | Water writes depth (`draw before fog` water: depth only here) | Sort exists; rules new |
| 19 | Decal layer 4 (water) | | New |
| 20 | Detail objects | SRCALPHA, INVSRCALPHA; no depth write | Have for an opened collection |
| 21 | Remaining transparents, sprites and weather, far to near | Depth GE, no write | Have |
| 22 | Fog screen | Additive | New |
| 23 | Lens flares | | Have |
| end | Colour correction blit | | New (passthrough) |

One-pass equivalent of 5–15 *[inferred]*: `rgb = L·T + (mirror + reflection) × mask`, `mask` = bump alpha × diffuse alpha × a lightmap-luminance term, then fog; shadows and dynamic lights change `L` first (3-ce §C.2.6).

## 3. Loading rules

| Rule | Detail | Ref |
|---|---|---|
| One BSP at a time | One global BSP; index 0 loads first; a switch (script or `bsp switch trigger volumes`) unloads the old one and reruns the sbsp postprocess | 1-ce §10; 3-ce §F.1.4 |
| Child merge | At load every root block of each child is appended with indices rebased, **except** `player starting locations`, `child scenarios`, `structure bsps`, `skies`, `detail object collection palette`, `scripts`, `globals`, `references`, `source files`. 10 of 59 scenarios, all campaign. The same postprocess rebuilds `bsp switch trigger volumes` from volumes named `bsp<source>,<destination>` | 2-ce §1.1, §1.8 |
| Creation order | Bipeds, vehicles, weapons, equipment, machines, controls, sound scenery, wherever they stand; then scenery and light fixtures whose position is in a leaf of the current BSP | 2-ce §1.2 |
| Skipped | Palette index −1 or empty; `not placed` bit 0 `automatically`; a name that already has an object | 2-ce §1.4, §1.6 |
| No effect | `not placed` bits `on easy`, `on normal`, `on hard` have **no reader in either build**. `use player appearance` acts only on script-created objects. MCC ignores the placement's permutation and change-colour tail | 3-ce §D.2; 2-ce §1.3 |
| Rotation | Radians: yaw, pitch, roll. Columns (forward, left, up) = `Rx(roll) · Ry(−pitch) · Rz(yaw)` | 3-ce §D.3 |
| Permutations | `desired permutation` picks region permutations named `-<n>`; ties use the global random seed | 2-ce §1.4 |
| At rest | Devices take `device groups[].initial value`, else flags `initially open (1.0)`, `initially off (0.0)`; `dead` units lie in a death pose (both *[HCEX only]*) | 2-ce §1.5, §10 |
| AI | Only encounters **without** `not initially created` spawn: a10 2 actors, a30 3, c20 28; a50, b30, d40 none | 2-ce §8 |
| Script-created | `not placed automatically` objects are absent: all 31 a30 vehicles, 377 of 542 kit bipeds. Sapien shows every placement | 2-ce §1.6, §11 |
| Multiplayer | With no game engine every vehicle placement is created. Netgame equipment spawns on the engine's tick; netgame flags and starting equipment make no object | 2-ce §1.7 |

## 4. Shader generation work list

Today (00 §4): pixel shaders are translated from the kit's `shaders\fx\`; vertex stages are hand-written; one 88-byte vertex format. The kit also ships every vertex shader as `vsh/<name>.vsh`; whether the translator can take them is not in the reports. Fogged vertex shaders share one block computing `F` from c6–c9; Baboon's stages write `F = 1`, the engine's no-fog state (3-ce §A.2.2, §A.2.9).

| Pass | Vertex stage | Pixel source (`fx/` unless marked) | Status | Textures and constants | Ref |
|---|---|---|---|---|---|
| Lightmap | `environment_lightmap`; 56-byte stream + 20-byte lightmap stream | `env_lm_normal`, `_no_lightmap`, `_no_illumination`, `_no_illumination_no_lightmap` | New | `bump map`, self-illumination `map`, lightmap, `vector normalization` cube; c10–c12 scales and animated uv; `material color`, self-illumination colours and functions | 1-ce §2.5, §3.2 |
| Diffuse texture | `environment_texture` | 27 files `env_tex_{normal,blended,spec_mask}_{…}_{…}` by `type` and the two detail functions | New | `base map` (anisotropic 8), two detail maps, micro detail; c10–c12 scales | 1-ce §2.6 |
| Specular lightmap | — | — | **Omit**: MCC zeroes its constants; every pixel is clipped | — | 3-ce §C.2.2 |
| Reflection | `environment_reflection_lightmap_mask`, `_mirror`, `_bumped`, `_flat` | `env_reflection_lm_mask`, `_mirror_flat(_specular)`, `_bumped` (types 0 and 2), `_flat(_specular)` | New | Bump map, `vector normalization`, `reflection cube map` or the mirror target; c0–c2 forward, colours, brightnesses; `lightmap brightness scale` | 3-ce §C.2.3–C.2.5 |
| Fog | `environment_fog` | `env_fog` | New | Two 16×16 fog density textures; pixel c0–c3 | 1-ce §5.4 |
| Fog screen | `convolution` (full-screen quad); the game also redraws structure and models for the depth ramp | `psh/fog_screen` (ramp: `psh/fog`, `psh/fog_akill`) | New; the one-pass form reads depth | Layers of `map`; c13–c20 transforms; weights c0–c3; colour c4 | 3-ce §A.1.8–A.1.10 |
| Object shadow | `model_shadow`, `environment_shadow` | `model_shadow`, `shadow_convolve`, `env_shadow` | New (CE shadows are off today) | Shadow map (border address), `linear corner fade`; c13–c17 | 2-ce §3.2 |
| Dynamic light | `environment_diffuse_light`, `environment_specular_light`, `_spot_light` | `env_diffuse_lights`, `env_spec_light_flat`, `_bumped` | New | Bump, gel cube, `distance attenuation`; c13–c17. Specular constants not transcribed | 2-ce §6.2 |
| sotr, schi, scex on structure | By first map type: `transparent_generic`, `_screenspace`, `_reflection`, `_object_centered`, `_viewer_centered` | `transparent_generic_shader.psh` compiled per shader from stage macros, plus a final fade stage; `chicago_shader.psh` | **Extend**: the pixel side with its fade stage exists *[digest]*; world-space vertex stages with the fog block are new | c10–c12; c13–c20 texture transforms with frame time; blend by `framebuffer blend function` | 3-ce §C.1.5–C.1.8, §C.1.12 |
| Glass on structure | `transparent_glass_tint`, `_reflection_bumped`, `_flat`, `_mirror`, `_diffuse_light` (lightmap stream) | The same names; `_diffuse` pass 1 with a lightmap, 0 without | Extend; mirror and lightmapped diffuse new | Tint c0; reflection c0–c3; lightmap; c21–c25 from the material lighting block | 3-ce §B.3.3–B.3.5 |
| Water | `transparent_water_opacity`, `_reflection`; `convolution` for the bump target | The same two; `transparent_water_bumpmap_convolution` | Extend: drawn today "without its ripples" | Bump target, `reflection map`; brightnesses, fog flag, per-group tint; c10 ripple scale and scroll | 3-ce §B.2.2–B.2.5 |
| Objects, sky | `model` family; `model_fogged` when planar fog reaches the object | `model_common.h` | Extend: c15–c25 per object; the fogged variant; four per-object fog constants (no-fog values today) | `c_fog_color_correction_0/E/1`, `c_fog_color` | 2-ce §2.8; 3-ce §A.2.5 |
| Weather, effect sprites | `effect` | `eff_normal_tint_alpha_blend`, `eff_normal_tint_mul_add` (the kit's weather) | Extend: `F` into vertex alpha | Sprite bitmap; CPU-built quads | 3-ce §D.1.9–D.1.10 |
| Detail objects | `detail_object_type0/1` | `eff_normal_tint_alpha_blend` | Extend (opened-collection path exists) | Sprite plate; c13–c19, c29 onward | 2-ce §4.3 |
| Decals | `decal` | `decal_shader` | New | `map`; c0 branch by blend function; c1 alpha reference | 3-ce §E.5 |
| Final blit | `screen` | `psh/color_correction` | New | Scenario flag | 1-ce §7 |

Where values come from:

| Scope | Values | Ref |
|---|---|---|
| Frame | c0–c5 view-projection and eye; game time; the water bump target | 1-ce §2.5; 3-ce §B.2.2 |
| Camera cluster | c6–c9 by a five-case table; fog pass c0–c3; clear colour; `z_far`; sky; weather; fog screen | 3-ce §A.2.8; 1-ce §5.4 |
| Object | c15–c25, reflection tint, shadow vector and colour, atmospheric fog amount at the object's centre | 2-ce §2.8; 3-ce §A.2.5 |
| Globals | `globals.rasterizer data[0]`: `vector normalization`, fog density maps, default maps, `distance attenuation`, `linear corner fade` | 1-ce §6 |

## 5. Builders to port

| Builder | Inputs → outputs | Size | Ref |
|---|---|---|---|
| Native sbsp decode | Material blobs (little-endian in a big-endian tag): `count × 56` rendered + `count × 20` lightmap vertices; `surfaces` ranges → per-material buffers with lightmap index, shader, flags, centroid, plane, lighting. blam-tags has only the JMS path | M | 1-ce §2.2; 01 §A2 |
| Load-time postprocess | Loose tags hold authored values; the game uses these. Shader type from group; senv, sotr, schi, swat, sgla zero defaults. gbxmodel: cutoffs reversed, `markers` built from the permutations' (empty in 468 of 469 models), uv scales, variant numbers. `decal`: defaults, `maximum sprite extent` recomputed (the stored 16.0 is wrong). `light`: cone cosines. `fog`: clamps | M | 1-ce §11; 3-ce §B.1.5, §C.1.2, §D.4, §E.3, §F.2 |
| Scenario model + child merge | Root + children → merged placements, palettes, names, device groups, decals | M | 2-ce §1.8 |
| Placements → objects | Section 3's rules → instances with transform, permutations, flags, device poses | M | 2-ce §1.2–1.5, §10; 3-ce §D.3 |
| Leaf and cluster lookup | `bsp3d_test_point` over `collision bsp[0]` → leaf → `leaves[].cluster`: camera cluster, scenery and decal membership | S | 3-ce §F.1.3 |
| Fog constants | The five-case c6–c9 table, fog pass constants, `z_far`, per-object constants | S | 3-ce §A.2.5, §A.2.8 |
| Fog screen layers | Eye density; per layer depth, weights and texture transform (rotation, strafe, wind, animation) | M | 3-ce §A.1.3–A.1.8 |
| Water bump target | The first water shader's ripples → 4 mips, with MCC's swapped ripple weights | S | 3-ce §B.2.2 |
| Object lighting | Ray 10 units down into the collision BSP → render triangle → nearest lightmap texel, base-map mip, normal, radiosity → `build_distant_lights`; five samples for static types, the centre for units and items | L | 2-ce §2.3–2.6 |
| Detail object decode | Cells and instances → position, type, frame, colour | S | 2-ce §4.2 |
| Runtime decal list | Merged scenario decals → point pulled back 0.1 along the direction (float32 exactly as given: its bits seed the generator), kept if in a leaf of this BSP | S | 3-ce §F.1.3 |
| Decal geometry | Seeded generator in exact call order; ray within 1 unit; basis; sprite and radius; 2D projection; flood across collision surfaces; clip; wrap pass (94% of placements are wrap types). Transcribed, with a Python reference in the scratch folder, which a reboot can clear | L | 3-ce §E.7, §E.8 |
| Weather still | Palette entry; N particles per type uniform in the box; 27 boxes, clip, fades, polyhedra exclusion | M | 3-ce §D.1.11 |
| Mirror view | Visible mirror → mirrored camera with the near plane on the mirror → a second target | M | 3-ce §D.5.1–D.5.3 |
| Shadows, lights, flares | Caster test and map; structure surfaces in the shadow box or light sphere; flare marker ranges per cluster | M | 2-ce §3, §6.2, §6.3 |
| BSP switch volumes (optional) | Trigger volumes named `bsp<source>,<destination>` → switch entries | S | 2-ce §1.1 |

## 6. Renderer requirements

| Need | Fact | Ref |
|---|---|---|
| Scale | One BSP: at most 57,532 triangles, 96,903 vertices, 566 materials, each opaque one drawn 3 to 6 times a frame (counted from section 2). Largest level (a10): 9 BSPs, 364,774 triangles. Placements: 788 (a10), 2,096 (c10). a10 reaches 204 shaders and 237 bitmaps (85 MB) | 02 §2, §3, §5 |
| Textures | Lightmaps `r5g6b5`, no mips, up to 1,024²; fog lookups `ay8`, `a8y8`. The engine decodes to RGBA8 only; a native 565 upload is not in the reports | 02 §2; 01 §A4 |
| Depth | Reversed as the game: wgpu has 0..1 clip depth, macOS OpenGL has no clip control. Water writes depth in the transparent phase. The one-pass fog screen needs depth readable | 1-ce §1.1; 03 §5.1; 3-ce §B.2.3, §A.1.10 |
| EQUAL-depth multipass | Passes 7–15 test EQUAL against pass 5's depth, so every structure vertex stage must give the same position. Equal depth across separate pipelines is not tested in the reports | 1-ce §2.5–2.8 |
| Destination alpha | The scene target needs alpha: reflection mask, water's reflection brightness, the fog screen ramp | 3-ce §C.2.1, §B.2.4, §A.1.9 |
| Blend, stencil, bias | DESTCOLOR/ZERO, DESTALPHA/ONE, ZERO/INVSRCCOLOR; ops ADD, REVSUBTRACT, MIN, MAX; alpha-only writes; two stencil modes; depth bias for decals and decal-flagged shaders. Alpha test is `clip` in the pixel shader | 3-ce §C.1.8, §E.5, §B.1.3–B.1.4 |
| Mirror clip | An oblique near plane, as the game. naga's GLSL front end refuses `gl_ClipDistance` | 3-ce §D.5.2; 03 §3.3.2 |
| Transparent sort | One list of structure, object and sprite groups: "draw before water", water (unsorted among itself), first-person last, then far to near by `centroid`. Decal-flagged shaders bypass it | 1-ce §8.2; 3-ce §B.1.2 |
| Caps | 512 rendered objects, 1,024 lens flares a frame, 128 lights gathered, 4,096 detail instances, 512 weather particles | 2-ce §4.3, §6, §9; 3-ce §D.1.3 |
| Targets, samplers | Scene, mirror, two 128² shadow targets, a 128² water bump with 4 rendered mips; no HDR. Anisotropy 8 and clamp-to-border (both in wgpu), LOD bias and max LOD | 1-ce §7; 2-ce §3.2; 3-ce §B.2.2, §B.2.4; 03 §3.2 |
| Lens flare occlusion | Baboon counts samples; wgpu queries are boolean | 03 §3.2 |

## 7. Corrections

Round 3 over rounds 1 and 2 (3-ce §2):

| Earlier | Now | Ref |
|---|---|---|
| The game never reads scenario `decals`; build from them or the runtime block (2-ce §5.1) | The sbsp postprocess rebuilds runtime decals from them at every load. Build from scenario decals only | 3-ce §F.1 |
| Specular lightmap adds light (1-ce §2.7) | Inert in the MCC tag build; live on the 360 | 3-ce §C.2.2 |
| Reflection `type` 2 uses `env_reflection_radiosity` (1-ce §2.7) | `env_reflection_bumped` | 3-ce §C.2.5 |
| Weather and particles draw at pass 17 (1-ce §1.2) | They queue and draw in the sorted pass 21 | 3-ce §D.1.9 |
| Decal-flagged shaders "get geometry flags 7" (1-ce §8.1) | That means drawn at submission in pass 14, unsorted | 3-ce §B.1.2, §C.1.3 |
| Difficulty bits, Euler order, cutoff reversal open or inferred (2-ce §9, §13) | No reader; yaw, pitch, roll; read | 3-ce §D.2–D.4 |

Round 2 over round 1: BSP switch entries are rebuilt at load from volume names (2-ce §1.1); sky light and radiosity fields are read only by the lightmapper (2-ce §2.10); 4 sbsps have detail objects, not all (2-ce §4.4). Lightmaps reach 1,024², not 512² (02 §2).

Against Baboon today:

| # | Finding | Ref |
|---|---|---|
| 1 | **sotr is not refused by Baboon**: 00 lists it as resolved, `ce/shaders/transparent.rs:668` draws it *[digest]*, and round 3 notes it already appends the engine's fade stage. Only its structure path is missing | 00 §4; 3-ce §A.2.9 |
| 2 | 399 of 618 object `model` references name the `.model` group and exist only as `.gbxmodel`. Baboon already loads `gbxmodel` whatever the group (`ce/object.rs:176-178`) *[digest]*; a level's dependency walk must too | 02 §4 |
| 3 | A CE BSP reaches the preview through JMS: no UVs, tangents, lightmap data or shaders. The card merges every ticked BSP; the game draws one | 00 §1.3; 1-ce §10 |
| 4 | The preview's constant light equals the game's global default. In a level the sbsp's defaults replace it when `default ambient color` red ≠ 0 (54 of 96 sbsps), and a lightmap sample replaces both | 2-ce §2.5 |
| 5 | senv is drawn through the model path. On structure the bump map shapes the lightmap pass and **its alpha is the cut-out** | 00 §4; 1-ce §3.2 |
| 6 | Baked detail objects carry their own position, type, frame and colour; level of detail is forced to the top in MCC, a manual pick today | 2-ce §4.4, §9 |

## 8. Open questions and risks

**Settle before building**

| # | Question | Why | Settled by |
|---|---|---|---|
| 1 | Do CE's shaders draw the same under wgpu? | Decides the backend. So far 11 CE pixel shaders pass naga and 59 of 59 CE and Halo 2 pass pairs became Metal pipelines; nothing drawn yet | `3-wgpu-proof.md`, in progress |
| 2 | Parity with the real game | Only the tag build was read, no frame compared; the specular lightmap may be live in the shipped game | Reference captures from MCC (3-ce §4) |
| 3 | Multipass as the game, or the one-pass equivalent? | Pipeline count, and whether EQUAL depth must hold | Draw one BSP both ways (3-ce §C.2.6) |
| 4 | Hand-write about 20 vertex stages, or translate the kit's `.vsh`? | The largest shader cost | Try the translator on one (00 §4) |
| 5 | Does blam-tags have a CE collision-BSP ray test? | Object lighting and decals need it; the leaf lookup is specified, the ray walk is not | Not in the reports (01 §A2) |

**Settle when the phase is built**

| Question | Ref |
|---|---|
| **Dead-unit pose**: which animation the placement selects; 330 of 542 biped placements are `dead` | 2-ce §13 #9 |
| Rules read in the 360 build only: `unit_place`, `encounter_create`, device poses | 2-ce §1.5, §8, §10 |
| Mirror image orientation in its target; depth-bias size and sign for decals | 3-ce §B.5, §D.5 |
| Water: whether the swapped ripple weights are a port slip; decode of p8 ripple maps | 3-ce §B.5 |
| Fog in the particle and contrail draw code; decal order inside a cluster; sotr animation curve tables; gbxmodel `blend shared normals` (4 models) | 3-ce §4 |
| Dynamic-light specular and gel constants; lens flare reflections and occlusion history; what replaces sample counts under wgpu | 2-ce §13 #8, #15; 03 §3.2 |
| Light fixture datum readers, `scavenger hunt objects`, MCC map fix-ups, netgame flags, `transition structure bsp` | 3-ce §4 |

## 9. Suggested build order

1. Engine readers: native sbsp decode with both vertex streams; a scenario model with the child merge; the load-time postprocess rules.
2. Renderer base shared with the other games: drawables with transforms, a world vertex layout plus lightmap stream, a free camera.
3. Opaque structure: lightmap and diffuse-texture passes, one BSP, every surface.
4. Cube reflection with its lightmap mask (89% of opaque materials); no specular lightmap.
5. Leaf and cluster lookup; then sky, the fog constants and the fog pass.
6. Transparent structure: the fog block, sotr and schi, then glass, then water with its bump target; the sort and the pass-14 exceptions.
7. Placements: merge, creation rules, rotation, BSP membership, permutations, device poses.
8. Object lighting sampler, per-object lighting and fog constants, `model_fogged`.
9. Object shadows; dynamic lights on structure.
10. Lens flare markers and sky flares; baked detail objects; weather.
11. Decals: the list from scenario decals, then the geometry builder.
12. Fog screen, mirrors, the colour-correction blit; optionally netgame equipment and AI at load.
