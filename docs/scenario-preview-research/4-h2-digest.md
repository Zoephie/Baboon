# 4 — Halo 2 (MCC) digest for the scenario-preview plan

From the Halo 2 reports `1-h2-level.md` (**1-h2**), `2-h2-placed.md` (**2-h2**), `3-h2-carryover.md` (**3-h2**), the round 0 reports (**00**–**03**) and the partial `3-wgpu-proof.md` (**3-wgpu**).

- Round 3 is folded in (2026-12-09 15:20); §7 lists what it corrected.
- Facts are `[read]` or `[tag]` in the source report unless marked `[inferred]`. "Not in the reports" means only that.
- MCC is the target; the 2003 layer numbers and placement loop are not (1-h2 §1.5; 2-h2 §0).

## 1. What a level is made of

| Element | Source: tag → block / field | Loose kit tags | How it draws |
|---|---|---|---|
| Structure clusters | `ltmp` `lightmap groups[0].clusters[i].cache data[0]` section (`raw vertices`, `strip indices`, `parts`, `subparts`); with no matching lightmap, `sbsp` `clusters[i].cluster data[0].section`. Shader: `sbsp.materials[part.material].shader` | Raw vertices (§5). ltmp copy when `groups[0].structure checksum` = the sbsp checksum | List 0, all template layers; classification `worldspace`; part `type` 0 and 5 skipped; layer 15 → sorted transparent (1-h2 §2, §3.1) |
| Instanced geometry | `ltmp` `groups[0].poop definitions[d].cache data[0]`, else `sbsp` `instanced geometries definitions[d].render info.render data[0]`; `sbsp.instanced geometry instances[j]` (`scale`, `forward`, `left`, `up`, `position`, `instance definition`, `lightmapping policy`) | Same | `rigid`; the transform as node matrix is `[inferred]` (1-h2 §2.1, §2.3) |
| Lightmap pages, incident direction | `ltmp` `groups[0].bitmap group`; image `cluster render info[c].bitmap index` or `instance render info[i].bitmap index`; raw vertex `primary lightmap texcoord`, `primary lightmap incident direction` | Ready: `a8r8g8b8`, no mips; palettes unread | Extern 11 `LIGHTMAP`, implementation 0; −1 or no lightmap → `rasterizer\default_2d`. The direction (attribute `incident radiosity`) is the bump term; its length is "accuracy" (1-h2 §3.2–3.5) |
| Per-vertex buckets | `ltmp` `groups[0].geometry buckets[b]` (`flags`, `raw vertices`), `instance bucket refs[i]` (`bucket index`, `section offsets`) | Raw vertices; the game builds streams from them at load | Implementation 1; streams offset by `section offsets[0]` (1-h2 §3.3; 3-h2 §7.2) |
| Sky | `scenario.skies[n].sky` → `sky` `render model`, `flags`, `render model scale`, `movement scale`, `global sky rotation`, `clear color`. n = camera cluster `scenario visible sky index`, else 0 under scenario flag `always draw sky` | Ready; postprocess defaults (scale 0 → 0.03, movement 0 → 1.0); negative `movement scale` used as written | Step 13; one sky; cull none, no depth write; layer-15 passes, implementation 0; no animation (1-h2 §4; 3-h2 §4.1) |
| Atmospheric fog | Cluster `scenario atmospheric fog index` → `scenario.atmospheric fog palette[]` (`mixers`, `interpolators`); else the cluster's sky (`scenario sky index`, then the visible sky, then the BSP's `default sky`): `atmospheric fog[0]`, `secondary fog[0]`, `sky fog[0]`, and the `lights[].fog[0]`, `fog opposite[0]` cones | Ready | Gather over ≤ 512 clusters; step 15 full-screen over depth-as-colour and `rasterizer\gradients`; modes 2–3 a sky-fog quad (1-h2 §5.1–5.4; 3-h2 §1.7, §4.2) |
| Planar fog | From the camera's cluster: `visible fog plane index` → `sbsp.fog planes[i]` → `scenario.planar fog palette[]` → `planar_fog`; else `planar fog designator` (immersed, no plane) | Ready | Mode 3: layer 16 on flagged sections, `fog\fog_planar` implementations 0–2 (1-h2 §5.4 C; 3-h2 §2.1–2.3) |
| Patchy fog | Fog palette entry, sky `patchy fog[0]`, or the `planar_fog` tag's when submerged → `patchy_fog` (`noise map`, flags `separate layer depths`, `sort behind transparents`) | Ready; no pixel source | Four animated noise layers into target 19, then a composite against depth; step 17 or 24 (3-h2 §2.4–2.5) |
| Water | `sbsp.water definitions[0]` if `fov` ≠ 0: `shader`, `section`, `height`, `horizon color`, `sun spot color`, bump and fresnel scales, `center`, `extents`, `fog near`, `fog far` | Ready | Step 16: a grid that follows the camera; pass 0 of layer 3; sky-only reflection about z = `height`; frame-copy refraction (3-h2 §9) |
| Decals | `scenario.decals[]` (`decal type`, `yaw`, `pitch`, `position`), `decal palette[]` → `decal` (`layer`, `radius`, `bitmap`) | **Rebuild**: `sbsp.runtime decals` empty; meshes clipped to collision surfaces at run time (§5) | Seven decal stages per visible cluster, steps 6, 10, 12; blend by `layer`; unlit (2-h2 §5; 3-h2 §8) |
| Decorators | `scenario.decorators[0]`: `grid origin`, `cell count per dimension`, `cache blocks[].cache block data[0].placements`, `groups`, `cells`; `decorator palette[]` → `decorator_set` | Ready; light baked per placement | List 0, the set shader's layers; cells within 40 wu, at most 256 (2-h2 §4) |
| Placed objects | `scenery`, `bipeds`, `vehicles`, `equipment`, `weapons`, `machines`, `controls`, `light fixtures`, `sound scenery`, `crates`, `creatures`, each with a palette | In resource tags (§3). `light fixtures`, `creatures` empty in all 68 kit scenarios | The structure's path and layers; devices posed (§5); sound scenery has no visual (2-h2 §1.2–1.3; 02 §3) |
| Environment objects | `sbsp.environment objects[]`, `environment object palette[]` | **Rebuild** as placements at sbsp load (§5) | As objects (2-h2 §1.8; 3-h2 §12) |
| Object lighting | A ray into the lightmap; `scenario.global lighting`, else `globals.default global lighting` → `chocolate_mountain` `lighting variables` | **Compute** (§5) | 80-byte record → `LIGHTMAP object …` externs; implementation 2 (2-h2 §2.1–2.4) |
| Per-vertex lit scenery | `ltmp` `groups[0].scenery object info[]`, `scenery object bucket refs[]`; scenery tag `lightmapping policy` ≠ `Dynamic` | Ready; the lightmapper baked the choice | Implementation 1, bucket streams (2-h2 §2.6; 3-h2 §7.1) |
| PRT objects | Render model `prt info`; `ltmp` `groups[0].lighting environments[]` | Ready | Layer 5; nearest environment (2-h2 §2.6) |
| Object shadows | Definition `lightmap shadow mode`; the record's shadow direction, opacity | Compute | Step 7: caster silhouette into target 10, blurred, projected on receivers; needs lightmaps; bipeds and vehicles by default (2-h2 §3; 3-h2 §6) |
| Scenario lights, lens flares | `scenario.light volumes[]`, `light volumes palette[]` → `light`; flares from `sky.lights[].lens flare` and a `light` tag's | Ready | Lights at step 9, layers 9–14 each; flares submit 18, occlusion 23, draw 26 (2-h2 §6; 1-h2 §1.3) |
| Weather | Cluster `weather` → `sbsp.weather palette[]` (`weather system`, `wind`) | Ready | Step 19; fades by portal distance; particle draw not in the reports (1-h2 §9) |
| Bloom, gamma, screen effects | Fog palette entry or sky `amount`, `threshold`, `brightness`, `gamma power`; `scenario.screen effect references[]` → `screen_effect` | Ready | Step 29; threshold 0.9, strength 0.375, overridden by the gathered amount; gamma 1.0 unless overridden (3-h2 §3; 1-h2 §7.3) |
| Nothing draws | Mirrors, `sbsp.markers`, `sbsp.decorators`, lightmap palettes (no reader); detail objects (not drawn in MCC); flocks at rest (no boids). Unread: `MGS2` light volumes | — | (1-h2 §1.1, §3.4; 2-h2 §1.8; 3-h2 §11, §13 #13) |

## 2. The frame

`render_scene`, scene type 1, MCC order. Row numbers are the step numbers of 1-h2 §1.3; "Today" is Baboon's Halo 2 object path, from 00 §3.2, §3.3 and §6.

| # | Stage (render layer) | Today |
|---|---|---|
| 1, 3, 4, 8 | texaccum (1), sh_prt (5), environment_map (8), selfillumination (7) | Yes |
| 2 | lightmap_indirect (3) | Implementations 2, 3 |
| 5; 25 | decal layer (20); selfibloomination (17) | Not in 00 |
| 6, 10, 12 | decal stages 0; 1; 2–6 | New |
| 7 | lightmap_shadows (10, blur, 11) | Own self shadow, another method |
| 9 | render_lights (9–14 per light) | Objects: point and gel lights |
| 11 | overlay (2) | Yes |
| 13 | sky | New |
| 14 | fog layer (16), planar mode; then depth copied to target 3 | New |
| 15 | atmospheric fog, full-screen | New |
| 16 | water (6, then `render_water`) | A static `water_pool*` stage |
| 17 / 24 | patchy fog, before or after transparents | New |
| 18, 23, 26 | lens flares | Yes |
| 19 | liquids, weather | Liquids yes; weather new |
| 20–22 | transparent layer (15), contrails, sorted transparents | Yes; sort rule differs (§7) |
| 29 | bloom, screen effects, gamma | Bloom only |

- 25 render layers; a template's `layer` enum maps to them by the table in 2-h2 §12 (1-h2 §1.2).
- No structure-before-objects rule: each visible part of a cluster, instance, object or decorator adds one primitive to list 0 with its template's layer mask, and each layer draws the list sorted by pass implementation, shader, geometry kind, vertex classification. Layer-15 parts become sorted nodes drawn at step 22 (1-h2 §1.4, §2.5).
- Depth-as-colour: in steps 1–3 every shader-system `.psh` also writes `COLOR1`, three 8-bit digits of `tc7.w / zwriteout.z`, to a target cleared to white and copied to target 3 at step 14. Unwritten pixels (the sky) decode to about 1.004 (3-h2 §1.5).

## 3. Loading rules

| Rule | Detail |
|---|---|
| Resources win | On every scenario load, each of 16 resource types whose reference in `scenario resources[0].references` is set has its scenario fields cleared and refilled from the `scenario_*_resource` tag; a NONE reference keeps the inline block. The game, Sapien, `tool`'s cache build and the lightmapper share the path. The type → field table and any index remap are still not in the reports (2-h2 §1.1; 3-h2 §10) |
| One BSP | One sbsp and one lightmap pointer. A switch clears both, loads `structure bsps[n].structure bsp` and `.structure lightmap`, swaps in the lightmap geometry. Nothing draws two (1-h2 §10) |
| At sbsp load | `structure_bsp_postprocess` rebuilds runtime decals (game only) and creates or syncs environment-object placements (2-h2 §5; 3-h2 §12) |
| Gates for any placement | `type` in range, palette tag present, `never placed` (0x40) clear, name not already live (2-h2 §1.5) |
| Map load | Types 0→12 in block order: `not automatically` (0x1) clear, and (always created, or named, or runtime policy ≠ origin BSP). Always created = named; biped, vehicle, weapon, equipment, machine, control, crate, creature; scenery whose model has `new damage info` (2-h2 §1.5) |
| BSP activation | Unnamed, not always created, `not automatically` clear, and (`bsp policy` `manual bsp placement` → its `manual bsp flags` bit; else `origin bsp index` NONE or this BSP): unnamed scenery, light fixtures, sound scenery (2-h2 §1.5) |
| Runtime policy | `always placed` → follows the object; `manual bsp placement` → flags; `default` + `source` structure → origin BSP; `default` + editor → origin BSP only for scenery, machine, control, light fixture, sound scenery that have one (2-h2 §1.4) |
| A static preview of BSP *b* shows | The two sets above, less always-created objects the game hides as not belonging in *b* (2-h2 §1.5) |
| It does not show | AI (only squads with `flags` 0x1000 `initially placed`; none in 05a); script-created objects; `netgame equipment` (spawned by a running game engine); `starting equipment`; players; `netgame flags` (2-h2 §1.7, §8) |
| Scenario lights | At map load, unless the light has `no illumination`; placement `lightmap type` `lightmaps only` → only in game modes 4, 5; a lens flare forces creation (2-h2 §6) |
| Devices | Power and position set straight to the group's `scenario.device groups[].initial value`; with no group, power 1.0 (0.0 with `initially off (0.0)`), position 0.0 (1.0 with `initially open (1.0)`) (2-h2 §10) |

## 4. Shader generation work list

Against 00 §4: pixel stages translate from the loose `.psh`; vertex stages are hand-written per leaf name, and an unknown name fails the pass. The fog, bloom, gamma and decal pixel shaders are compiled `ps_5_0` blobs with no kit source, each decoded to a formula in round 3 (3-h2 §12, appendix A).

| Item | Status | Needs |
|---|---|---|
| Lightmap layer, implementations 0 and 1: `lightmap_perpixel_*` with `<pass>_0.psh`; `lightmap_pervertex_*` with `_1.psh` | **New** | 0: attributes `secondary texcoord`, `incident radiosity`, extern 11 per draw. 1: attribute `color`, incident direction in texcoord 3 (1-h2 §2.4, §3.3, §3.5) |
| Implementations 2, 3: `lightmap_dynamic_*` | Exist; **extend** | 2: a per-object record, not the frame's `DEFAULT_*` constants. 3: unlit structure gets a NULL record (black, `env brightness` 1.0); its use of an object's record is unread (2-h2 §2.1, §2.7; 3-h2 §13 #6) |
| Depth output in layers 1, 3, 5 | **New** | The `.psh` `#ifdef MRT` branch: `COLOR1` from `tc7.w` and c16 (3-h2 §1.5) |
| World (0) and rigid (1) classification of the existing layers | **Extend** | One vertex type today (1-h2 §2.3; 00 §4) |
| Sky: `transparent_generic_default_sky`, `transparent_generic_reflection_sky` | **Extend** | Mapped to the plain stages today (1-h2 §12; 00 §6) |
| Planar fog: vertex `fog_planar`, `fog_planar_{0..3}.psh` | **New**, kit source | Vertex c12–c17; `FOG …` externs (name ↔ value `[inferred]`); externs 14, 15 (3-h2 §2.3) |
| Water: vertex `water`, `water_static`, `water_pool`, `water_pool_static`, `water_edge_blend`; 13 `water_*_0.psh` | **Extend**, kit source | Vertex c22–c25, pixel c0–c3; externs 19, 20 (3-h2 §9; 00 §6) |
| Decorators: vertex `decorator`, `decorator_decal` | Exists for an opened set; **extend** | Five constant rows at register 203 per model placement (2-h2 §4; 00 §6) |
| Shadows: `shadow\shadow_generate` implementation 0 (vertex `shadow_buffer_generation_lightmap`); `shadow_apply_combined` implementation 4 (vertex `shadow_buffer_application_lightmap`) | **New**, kit source | Externs 8, 13; vertex c40..c48, unreduced; a 4-tap blur between (3-h2 §6) |
| Fog full-screen: atmospheric (blob 0), sky fog (8), patchy layers (6 / 7), patchy composite (1 / 3) | **New**; pixel hand-written, vertex `screen_<n>_stage` from the kit | Two independent decodes agree on 0 and 8; 2, 4, 5 never run. Formulas, texcoords, constants, blend: 3-h2 §1.2, §1.4, §1.7, §2.5 |
| Decal stages: kit vertex `decal`; five pixel blobs | **New**; pixel hand-written | Output and blend per `layer`; colour in c202 (3-h2 §8.4) |
| Bloom: threshold, 4-tap blur, composite blobs, a copy | Exists (`h2/bloom.rs`); **check, extend** | Whether today's matches the chain is unchecked; per-cluster override (3-h2 §3.1–3.2) |
| Gamma; screen effects | **New**; hand-written | Gamma `pow(in.rgb, c0.x) + c0.y`, identity at the defaults. How a `screen_effect` drives its blobs is not in the reports (3-h2 §3.3, appendix A) |

- Texture `source extern`s (an unknown one silently empties the layer today, 00 §4): 3 texaccum (target 1); 5 framebuffer; 6 target z (3); 8 target shadow (10); 11 `LIGHTMAP`; 13 shadow buffer (9); 14, 15 `rasterizer\gradients` images 0, 1; 19, 20 water reflection, refraction (21, 22) (3-h2 §12, §1.6; 1-h2 §3.3).
- wgpu: the 48 translated Halo 2 pixel sources pass naga and all 59 Halo CE + Halo 2 stage pairs became Metal pipelines; the report is partial and compares no pictures yet (3-wgpu §1). Occlusion queries are boolean: lens flare brightness (03 §3.2).

| Scope | Constants | From |
|---|---|---|
| Frame | Vertex c[0..3]; pixel c16 `zwriteout` = (1, 0, z_far − z_near, 1); fog c0–c2, `TEXCOORD1`–`2`; planar fog c12–c17; patchy `layers[4]`; water; bloom, gamma. Unresolved: vertex c[6], c[5].w, c[172] | Camera; `render_fog`; water definition (3-h2 §1.4, §1.7, §2.3, §2.5, §3, §9, §13 #11) |
| Cluster | Lightmap image; fog-layer flags `0x80`, `0x100` | `cluster render info`; fog mode (1-h2 §3.3, §5.4) |
| Instance | Rigid matrix `[inferred]`; lightmap image; bucket offsets; lightmap mode | `instance render info`, `instance bucket refs`, `lightmapping policy` (1-h2 §2.4, §3.3) |
| Object | Record → colour externs 14–17, 23, 24, 35 and value extern 23; four change colours; lit-scenery offsets; as a shadow caster, c40..c48 | §5 sample; placement; `scenery object bucket refs` (2-h2 §2.1, §2.6; 3-h2 §6) |

## 5. Builders to port

| Builder | Inputs → outputs | Size | Section |
|---|---|---|---|
| Resource merge | Scenario + resource tags → the blocks the game holds | M; table and remap still not in the reports | 2-h2 §1.1; 3-h2 §10 |
| Environment objects → placements (at sbsp load) | `sbsp.environment objects`, palette → placements appended to the exported type's block (flags \|= 0xB0; id = `unique id`, BSP, type, source structure) where none matches | S | 2-h2 §1.8; 3-h2 §12 |
| Lightmap geometry swap | sbsp, `ltmp` `groups[0]`, two checksums → sections from the ltmp copy | S | 1-h2 §3.1 |
| Section decode, vertex streams | `raw vertices` (196 bytes), `strip indices`, parts, `section lighting flags` → position, texcoord, tangent frame, lightmap UV, incident radiosity (zero → 1e-5), colour | M: the engine has no native Halo 2 sbsp decode | 1-h2 §2.2–2.3; 01 §A2 |
| Bucket `cache data` build | `geometry buckets[].raw vertices` → incident direction (float3 at +12, clamped to ±1) and colour (bytes × 255, from +0) streams; the "loaded" test is always true | S | 3-h2 §7.2 |
| Object light sample | Position, 1 or 5 rays, the hit's lightmap texel or bucket colour, incident vector, base-map texel; sky fallback → 20-byte radiosity | L; how a hit yields the triangle and UVs is not in the reports | 2-h2 §2.4 |
| Global-lighting mapping; object lighting with no lightmap | Radiosity + the `chocolate_mountain` element for the type → 80-byte record. No lightmap = a zero sample: under the shipped tag, black direct light, ambient 0.0336. Hard-coded fallback as written: 15 radians, k = 1.18 for biped, vehicle, weapon, else 0.75 | M | 2-h2 §2.4; 3-h2 §5 |
| Fake lightprobes | Objects with `use static massive lightmap sample` → averaged record | M; ray count lost | 2-h2 §2.5 |
| Fog gather | Cluster queue, palettes, mixers, skies with their light cones, the camera cluster's planar fog → `render_fog` (mode, colours, distances, clear colour, far clip, sky on/off, patchy values, bloom override) | M; queue distance rule not in the reports | 1-h2 §5.1–5.3; 3-h2 §2.1–2.2, §4.2 |
| Patchy fog animation | `patchy_fog` fields, camera motion, time, wind → four layer constants, UV rows, noise frames | M; wind retarget exponent lost | 3-h2 §2.5 |
| Shadows as blurred silhouettes | ≤ 32 casters, 4 kept at full strength; a projective fake light per caster → silhouette in target 10, two 4-tap blurs, apply at blend factor = caster alpha | M; projection matrices unreduced | 3-h2 §6 |
| Decals | Merged `scenario.decals` → per-cluster runtime list (direction yaw × π/127, pitch × π/254; position 0.1 wu back) → ray onto the structure or instance collision BSP; position-seeded rotation, radius, colour; chain and overlap rules; flood over adjacent collision surfaces clipped to the rectangle | L; surface tests and the clip unreduced; the random generator is not in the reports | 2-h2 §5; 3-h2 §8.1–8.3 |
| Water | Definition, camera → a grid placed by camera heading, scaled 1.5 × the camera's distance from the plane; sky-only reflection (target 21); frame copy (22) | M; c21 and the full mesh matrix unreduced | 3-h2 §9 |
| Decorator cells | `decorators[0]` octree, records → visible cells' draws | M; record decode exists | 2-h2 §4; 00 §6 |
| Device pose | `device groups`, device flags → position animation at the group value | S–M | 2-h2 §10 |
| Placement filter; name postprocess; sky matrices; scenario lights; transparent order (`sbsp.transparent planes`); LOD and fade (`model` `reduce to L1…L5`, `disappear distance`, `begin fade distance`) | Rules only | S each; LOD distance scale unknown | 2-h2 §1.4–1.6, §6, §9; 1-h2 §4.3, §2.5 |

## 6. Renderer requirements

| Requirement | Numbers |
|---|---|
| Largest level, `07a_highcharity`, all 8 BSPs | 323,055 unique and 413,680 drawn triangles; 395,362 vertices; 499 clusters; 1,089 instances; 1,867 material slots (02 §2) |
| One BSP, kit maximum | 133,265 drawn triangles; 274 clusters; 595 instances; 589 material slots; sbsp 32.9 MB, lightmap tag 45.9 MB (02 §0, §3) |
| Objects | 07a: 1,196 placements, 113 object tags, 88 render models; engine maximum 5,176 (02 §2, §5; 2-h2 §1.2) |
| Shaders, bitmaps | 07a: 358 and 542, 182 MB on disk; every structure material is a `shader` (02 §3, §5) |
| Lightmap memory | Uncompressed `a8r8g8b8`: 236.1 MB over 07a, 107.2 MB in one of its BSPs, 81.9 MB for `coagulation`; 541 images in one BSP seen; pages to 1024² (02 §2; 1-h2 §3.4) |
| Primitive list, transparents | One state-sorted list per layer for structure, objects and decorators; transparents back to front by sort layer, optional plane, view depth; engine caps 850 visible sections, 1,024 transparent nodes (1-h2 §1.4, §2.1, §2.5) |
| Targets (`R8G8B8A8` unless noted; Q = 1024 at top quality) | Texaccum (1); depth-as-colour (3), `B8G8R8A8`, a second output in steps 1–3, read by fog, patchy fog, water; patchy layers (19), half size; water reflection, refraction (21, 22), Q × Q/2; bloom (5–8), 480, 240, 120 high (3-h2 §3.4, §1.5) |
| Shadow buffers | Silhouette target 10, Q/4 square, with scratch 11. Target 9, Q², `R32_FLOAT`, serves dynamic lights and self-shadowing only (3-h2 §6, §3.4) |
| Decorators | 40 wu box about the camera; at most 256 visible 8 wu cells; 25,353 placements in the fullest scenario (2-h2 §4; 02 §3) |
| Per draw | Up to 6 vertex streams with offsets, a lightmap texture; blends beyond alpha: blend-factor "over", `MAX`, `DESTCOLOR, SRCCOLOR`, `INVDESTCOLOR, ONE` (1-h2 §2.3, §3.3; 3-h2 §1.7, §3.2, §8.4) |

## 7. Corrections to what Baboon does today

| Today (00) | The game |
|---|---|
| Ticked BSPs merged and drawn together (§1.3) | One BSP active (1-h2 §10) |
| BSP through the ASS scene: sbsp's own sections, positions and normals, flat colour (§1.3) | The ltmp copy (split on lightmap seams) with UVs, tangent frame, lightmap streams, `materials[].shader` (1-h2 §3.1) |
| Lightmap layer at 2 and 3 from `DEFAULT_*` constants (§3.4) | Those equal `render_lighting_default`, overwritten on a state's first update. With lightmaps: structure 0 and 1, lit scenery 1, other objects 2, sampled. Without: black direct light, ambient 0.0336 (2-h2 §2.2, §2.6; 3-h2 §5.1) |
| Self shadow before environment; overlay before lights (§3.2) | Environment (4), shadows (7), self-illumination (8), lights (9), overlay (11). By comparing the reports; neither states it (1-h2 §1.3) |
| One 2,048² depth shadow map over the preview bounds, stencil mask (§3.3) | No depth compare: a blurred silhouette in a 256² target per caster, projected on receivers; 4 at full strength; none without lightmaps (3-h2 §6) |
| Bloom at ¼ size (§3.3) | Threshold at 480 high, two downsamples, four 4-tap blurs at 120 high, composite `dst + src·(1 − dst)`, strength 0.375; match unchecked (3-h2 §3.2) |
| Lights flagged "lightmaps only" dropped (§6) | Scenario lights: the placement's `lightmap type` decides and a lens flare forces creation. Which field Baboon tests is not in 00 (2-h2 §6) |
| Transparents sort by batch centroid (§3.3) | Sort layer from shader flags `water`, `sort first`; `transparent planes`; depth of part `position` along camera forward (1-h2 §2.5) |
| Template level of detail 0 only (§4) | Template LOD per part; object LOD by distance (1-h2 §1.4; 2-h2 §9) |
| Sky, water, decorators, gamma | Stand-ins or absent today; the game's are in §1 and §4 (00 §3.4, §6) |

Contradictions between reports; the later holds:

| Topic | Earlier | Later |
|---|---|---|
| Environment objects | 1-h2 §9: no reader. 2-h2 §1.8: at scenario load `[inferred]` | 3-h2 §12: placements, made by `structure_bsp_postprocess` |
| Decorator source | 1-h2 §9: unresolved | 2-h2 §4: the scenario's |
| Inline or resource | 02 §3, §6: inline, truth unknown | 2-h2 §1.1, 3-h2 §10: resources |
| Decorators "already handled" | 1-h2 §12; 2-h2 §4 | 00 §6 (the code): an opened set only |
| Atmospheric fog pass | 1-h2 §5.4: texcoords 2, 3; modes 1, 4, 5 | 3-h2 §1.3: `TEXCOORD1`, `2`; also planar separate mode |
| Water bump constants | 1-h2 §8: time-rotated | 3-h2 §9: by camera heading + `rotate_offset` |
| Shadow light | 2-h2 §3: orthogonal; size not found | 3-h2 §6: projective, field of view 0.00556; target 10 |
| Fallback exclusion angle | 2-h2 §2.4: 15° | 3-h2 §5.2: 15 radians, unconverted; port as written |
| Detail objects | 1-h2 §9: not traced | 3-h2 §11: not drawn in MCC |
| Index type, **unresolved** | 01 §A5: sbsp `strip indices` are lists despite the name | 1-h2 §2.2: a list unless the section has flag `0x200` and the part lacks `override triangle list`. Round 3 does not address it |

## 8. Open questions and risks

**Must settle before building**

| # | Question | Settled by |
|---|---|---|
| 1 | Lists or strips for structure parts (§7) | Where section flag `0x200` is set, against a kit BSP |
| 2 | The object light sample needs a ray hit yielding a triangle with its lightmap and base-map UVs; the object-on-object branch is unreduced (2-h2 §2.4; 3-h2 §13 #12) | Reduce `M 0x8FD7E0`, `0x8FDB70` |
| 3 | Resource merge: the 16-type table and any index remap (3-h2 §10) | Table `M 0xE471D0`, copy `M 0x4BD9C0` |
| 4 | wgpu: Halo 2 shaders become pipelines, but no picture is compared yet (3-wgpu §1) | The full `3-wgpu-proof.md` |
| 5 | Owner's calls: one BSP against today's ticked set; keep or drop the game's two depth inexactnesses in fog; quality Q (1-h2 §10; 3-h2 §1.5, §3.4) | The owner |

**Settle when that phase is built**

| Question | Source |
|---|---|
| Decal surface tests (`M 0x571E70`), sprite extents, the random generator | 3-h2 §13 #2 |
| Shadow projection matrices, c40..c48, tracker ordering; water c21, mesh matrix, mip bias | 3-h2 §13 #4–5 |
| How implementation 3 uses an object's record; instances in mode 3 `[inferred]` | 3-h2 §13 #6; 2-h2 §2.7 |
| Patchy fog wind retarget exponent; `invert planar fog priorities` | 3-h2 §13 #1, #9 |
| `[inferred]` links: the caller that builds buffers at tag load; `FOG …` extern name ↔ value | 3-h2 §13 #3, §2.3 |
| Dynamic lights on structure (layers 9–14); `MGS2` light volumes | 1-h2 §13 #16; 3-h2 §13 #13 |
| LOD distance scale; fake lightprobe ray count; vertex c[6], c[5].w, c[172]; lightmap mode 4 | 3-h2 §13 #8, #11; 2-h2 §2.5 |
| Any palettised lightmap in the kit; whether `h2/bloom.rs` matches the chain; the 8-bit depth-digit error | 3-h2 §13 #10, #14–15 |
| How a `screen_effect` is applied; weather's particle draw; the vertex-shader leaf names structure and sky templates use (only families and `lightmap_perpixel_tex_detail` are named) | Not in the reports |

Closed by round 3 (3-h2 §12): fog shaders, depth write side, bucket `cache data`, the record with no lightmap, planar fog selection, patchy fog animation, bloom defaults, shadow kind and size, the decal build, `tool` and Sapien on resources.

## 9. Suggested build order

Question numbers are §8's.

1. **Scenario model**: resource merge, environment objects → placements, the BSP list. Waits on #3.
2. **Geometry decode** in the engine: sections with lightmap streams, `ltmp` tables and buckets, the swap. Waits on #1.
3. **Renderer base**, shared with the other games: drawables with transforms, per-draw constants and streams, the per-layer sorted list, a free camera. Waits on #4, #5.
4. **Structure, textured**: world and rigid vertex stages on the existing `shad` resolve, with the depth output.
5. **Lightmap layer** implementations 0 and 1, the `LIGHTMAP` extern; mode 3 with no lightmap.
6. **Transparent nodes**.
7. **Fog gather, sky, clear colour, far clip**: the gather decides whether the sky draws.
8. **Atmospheric and sky fog**; then planar; then patchy.
9. **Placements**: per-BSP filter, instances, variants, change colours, device poses, LOD and fade.
10. **Object lighting**: ray sample, mapping, lit scenery, PRT; then shadows. Waits on #2.
11. **Decorators** from the scenario's cells.
12. **Scenario lights, lens flares**.
13. **Water**.
14. **Decals**.
15. **Post**: bloom chain and override, gamma, screen effects.
16. **Weather** and the unread remainder.
