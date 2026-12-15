# Halo 4 (MCC): level preview digest

Planning input, 2026-12-09. Sources: `1-h4-level.md` (1-h4), `2-h4-placed.md` (2-h4), `3-h2a-delta.md` (h2a, as it stood at 15:07), and the Halo 4 parts of 00, 01, 02, 03 and the README log.

- Unmarked = `[read]` in the MCC build, `[tag]` or `[source]`. *[X]* = Xbox 360 build only. *[asm]* = MCC disassembly (Hex-Rays refuses). *[scan]* = call-site scan. *[inferred]* is the reports'. *[digest]* = my joining of two reports.
- Both rounds are partly helper-derived, spot-checked (each report's "Division of labour").
- **H2A** notes rest on an instruction comparison of the two exes and on the definitions; no H2A tag or shader source is on disk.
- M60 = `m60_rescue`, GV = `ca_gore_valley`.

## 1. What a level is made of

"Ready" = usable as stored in loose kit tags. Stages are section 2's; entries are `entry_point_enum` numbers.

| Element | Source | Loose tags | How it draws | Ref |
|---|---|---|---|---|
| Structure | Valid lightmap: `Lbsp.imported geometry` (+316); else `sbsp.render geometry` (+1188). Materials `sbsp.materials` (+352). Instances: 4×3 at +0…+51, `flags` +54 | **Rebuild.** `api resource` is null everywhere: buffers from `per mesh temporary[].raw vertices` (104 B) / `raw indices`. 246 of 278 level BSPs have no cluster triangles: all is instances | Stages 1, 6, 11. One draw per part per instance: matrix + compression info | 1-h4 §2.1–2.5, §3.6; 02 §3 |
| Prefabs | `sbsp.external references[]` (+1460, 112 B) → `prefab.bsp reference` | **Rebuild** (merge). 2,676 of 2,954 sbsp are prefab bodies; 71,734 references; 139 dangle | As level-BSP instances, lit from the level `Lbsp` | 1-h4 §10.2–10.3 |
| Per-pixel lightmap | `Lbsp` +60 colour (DXT5 array ×2), +76 direction (DXN array ×3, signed *[inferred]*), +92 analytic (x sun, y AO); scalars +20 / +24; size +304 / +306; UVs `imported geometry.per_instance_lightmap_texcoords[i]`. Refinement +108, +124, +140 (139 `Lbsp`) | Ready: no mips, linear. 93,561 instance records | Entries 2–6, 34–36; `include\lighting\vmf.fxh`; UV stream `TEXCOORD1`; re-reads albedo, normal, shadow mask | 1-h4 §2.4, §3.3–3.6 |
| Per-vertex, probe | `Lbsp` +156 (r5g6b5 array ×5, 1,024 wide), +172 AO; `instances[i]` +2 block, +12 offset; `Lbsp.probes[]` (+212) by `instances[i]` +4 | Ready. 96,718 and 4,585 records | Entries 7, 37: the vertex shader fetches texel `SV_VertexID + offset`. Entry 8: probe as constants | 1-h4 §3.5–3.6 |
| Sun, analytic lights | `Lbsp` +36 direction, +48 intensity, flag 0x200; `instances[i].analytical light index` (+8): 0xFFFF sun, else `stli.generic light instances[]` | Ready | The sun is a baked scalar: cascade extents 0 and shadow mask (g 1, b 1) give a still view with no cascade. Analytic: per-instance constants, entries 4 / 5 | 1-h4 §3.4–3.5, §3.8 |
| Sky | `scenario.skies[]` (+220) `sky` = a `.scenery`; per view `structure bsps[camera BSP].default sky` (+70) | Ready | The ordinary object loop, no sky state: albedo after structure and objects (depth test and write); lit last, `static_probe` under the cleared sample (self-illumination only); its transparents first. No scale | 1-h4 §4; 2-h4 §4 |
| Atmosphere fog | `scenario.atmosphere[]` (+1388 → `fogg`), `atmosphere globals` (+1852), `atmosphere dumplings[]` (+844); cluster `atmosphere index` (+25) | Palette ready (in children). Cluster index −1 in every loose sbsp: **rebuild** | Stage 15: explicit 128 writes a 256² table, then a full-screen apply over every opaque pixel, sky included. Transparents fog per vertex from that table | 1-h4 §5.1–5.3 |
| Patchy and volume fog, shafts | `atgf` + blended `fogg`; volume fog = transparent instance parts whose shader has `is_volume_fog` | Ready | Explicit 56; stage 10 + explicit 25 (MCC ×32); explicit 209 in post | 1-h4 §5.4–5.6 |
| Water | Cluster-mesh parts flagged `is water surface`, shader flag `is_water`; `raw water data[0]` | **Rebuild**: 192-byte triangle records. Rare | Stage 14: compute tessellation (explicit 239), material entry 2 (positional; 4 with ripples), vertex type 18 reading the buffer by `SV_VertexID`, then depth-only. A still surface can go unsubdivided | 1-h4 §8 |
| Decals | `scenario.decals` (+920, 60 B), `decal palette` (+932 → `decs`) | **Rebuild**: projected at run time. 383 in the kit | Stage 6 (into albedo RGB, normal RG) or 14, by `decals[i].flags` bit 0; embedded material, vertex type 4, entry 0 | 1-h4 §9.1; 2-h4 §7 |
| Decorators | `scenario.decorators[0].sets[]`: `decorator set`, `placements[]` (80 B) | **Rebuild** at every BSP connect | Stage 5: explicit [47, 70–73, 82, 203][`render shader`], vertex type 15, instanced non-indexed strips, stencil mode 9, packed RGBk into albedo; stage 12 moves it to the lit target | 2-h4 §6; 1-h4 §1 |
| Placed objects | 15 placement blocks and palettes (2-h4 §1.1), `object names` (+324) | Ready after the merges; `can attach to bsp flags` (+140) is 0 on disk | Stages 6, 11, `static_probe`. 147 render models with their own `Lbsp` (+368) use entries 10 / 11 / 36 / 37; Forge pieces (entry 9, runtime baker) fall back to `static_probe`. Poses at rest: 2-h4 §1.3, §13 | 2-h4 §1, §2.7–2.8 |
| `structure_meta` | `structure bsps[i].structure metadata` (+32) → `smet`: `Objects`, `Effects markers`, `Light Cones`, `Airprobes` | **Rebuild** (merged at load). 6,754 markers (4,867 `effe`, 526 `lens`); 2,026 cones | Effects spawn at BSP activation *[asm]*; flares at stage 17; cones are transparent elements with the `licn` material *[X]* | 2-h4 §1.5, §8.6, §10 |
| Object lighting | `Lbsp.airprobes` (+1000, 80 B), lightmap textures, `Lbsp.probes`, `stli`, `aulp` (`structure bsps[i]` +104) | **Compute** once per still object (268-byte sample) | Fills `ps_model_vmf_lighting[4]`, `ps_model_sh_lighting[8]`, sun triple, analytic quintuple, 3 bools: what the preview sets today | 2-h4 §2 |
| Object shadows | `object.lightmap shadow mode` (+60), `object.flags` bit 0; BSP flag `make all shadows blob` | Compute | Stage 9: per-caster map (entry 13), variance blur, screen-space volume into shadow-mask g / b *[X]*. Default: biped, vehicle map; weapon, crate blob; scenery none | 2-h4 §3 |
| Reflections | The material's own `reflection_map` | Ready | No kit shader samples an engine cubemap | 1-h4 §9.2; 2-h4 §5 |
| Runtime lights | `sbsp.structure lighting_info` (+52) → `stli.generic light instances` (+16) in `light mode` Dynamic | Ready. About 4% of instances | Stage 13 over the G-buffer: explicit 187 / 204. Kit: 15 forward spots (entry 25), 86 shadowed, 69 gobos | 2-h4 §8 |
| Camera effects | `cfxs` per parameter: cluster palette (`camera fx palette` +1400 by cluster `camera fx index` +26) → `scenario.camera effects` (+1804) → globals default | Ready; cluster index rebuilt | `E = 0.66943 × 2^stops`, bloom, filmic curve, up to two 3D LUTs, FXAA | 1-h4 §7 |
| Imposters, fades | `sbsp` +652; `model.imposter model` | Optional | Explicit 117 / 116. Object fade is a 16-level stencil stipple; cut at `disappear distance` (default max(100R, 25)) | 1-h4 §2.3 *[X]*; 2-h4 §12 |
| Not drawn in MCC | | | SSAO, cloud shadows (both builds, every request traced). Rain, planar fog, wetness, underwater fog *[scan]*. Simple and cheap lights | 1-h4 §5.7, §7.3, §9.5; 2-h4 §3.4, §8 |

Object types (2-h4 §1.1, §10; 02 §3): biped, vehicle, weapon, equipment, terminal, scenery, machine, control, dispenser, crate, giant (none placed), creature (1) and effect scenery (98; draws its `attachments`) draw; sound scenery (9,901) and spawners do not.

**H2A:** assembly, entry selection, lightmap constants, fog, sky, decals and camera effects are instruction-identical. This build **does not draw placed decorators** (load side intact; retail unknown). Water: no ripples, always entry 2, no lightmap constants; underwater, a full-screen pass (explicit 58) replaces the surfaces. Kit list: 10 level roots, 13 level BSPs, 122 prefabs (h2a §0, §1, §3.9, §3.12, §4).

## 2. The frame

`c_player_view::render` (1-h4 §1). "Has" = Baboon draws it for a Halo 4 object today (00 §3.2–3.3).

| # | Stage | Targets (MCC) | Baboon |
|---|---|---|---|
| 0–1 | Level constants; z prepass (entry 13) | `depth_stencil` D32_FLOAT_S8 | New; prepass optional *[digest]* |
| 3 | Clear | `albedo` R8G8B8A8 sRGB, `normal` R10G10B10A2 | Has, as RGBA16F |
| 5 | Decorators, imposters: packed lit colour under stencil | albedo | Decorators draw in the lit loop today |
| 6 | Albedo: structure, objects, sky, shadowed transparents, decals | albedo + normal + depth | Objects: has. Rest: new |
| 9 | Object shadows (sun cascades: skip) | `shadow_mask` R10G10B10A2; maps D24S8 | Has one 264² map |
| 10 | Fog volumes | R16G16_FLOAT | New |
| 11 | Static lighting: clear, objects, structure, sky | `accum_LDR` **R11G11B10_FLOAT**, depth read-only | Objects: has. Structure: new |
| 12 | Single-pass composite, explicit 144, stencil mode 25 | accum | New |
| 13 | Screen-space lights, effects | accum | Has; no gobo or shadow |
| 14 | Post-lighting decals, water | accum (double-buffered) | New |
| 15 | Screen fog | table RGBA16F 256² → accum | New |
| 16 | Transparents: sky's, then the sorted list | accum + depth | Sort: has. Structure parts, fog, cones: new |
| 17 | Distortion, lens flares | accum | Has |
| 18 | Bloom, light shafts, composite, FXAA | RGBA16F chain → `display` RGBA8, gamma 2.0 | Bloom, curve, LUT: has. Shafts, FXAA: 00 does not say |

- Lit clear: zone-set `flags` bit 3 → none; bit 4 → `sky clear color` (+400); else (1, 4, 8)/255 (1-h4 §1).
- The scene is stored × E/8: `ps_view_exposure = (E/8, 8, E, 1)` (1-h4 §1.2).
- **H2A:** same 238 calls in order. Default clear (32, 128, 255)/255; default shadow mask white; surface indices from 54 up two lower; texture slots six lower (bind by name); bloom not scaled by resolution; one vector per LUT (h2a §3.1–3.7).

## 3. Loading rules

| Step | Rule | Ref |
|---|---|---|
| 1. Scenario tree | Load every `child scenarios[].tag` recursively, no mode filter. Merge pre-order, depth-first, into a copy of the root: blocks appended; root struct and one-element blocks merged in place (root wins); script blocks skipped; only the object-type, character and big-battle creature palettes de-duplicate. Block-index and block-flags fields are then remapped. 400 of 454 scenarios are children; M60's root holds 7 of 1,031 placements | 1-h4 §10.5; 2-h4 §14.1 |
| 2. `structure_meta` | Per BSP at scenario postprocess: `Objects` → placements and names; `Effects markers` → `cutscene flags` + `scenario attached effects` / `lens flares`; `Light Cones` → `scenario attached light cones`. Those blocks are empty in every kit scenario | 2-h4 §1.5, §8.6 |
| 3. Zone set | `zone sets[]` (+256) `bsp zone flags` (+268) = the BSPs loaded together: 1–11 kit-wide, at most 3 of M60's 27 | 1-h4 §10.4; 02 §2 |
| 4. Each BSP | Prefab merge (when `sbsp.flags` has `has instance groups` and not `external references converted to io`) → seven validity tests (checksum `Lbsp +4` = `sbsp +48`; mesh, instance, compression, material counts after the merge; a colour or per-vertex bitmap) → `Lbsp +316`, else `sbsp +1188` unlit | 1-h4 §3.2, §10.3 |
| 5. Lightmap | `scenario.new lightmaps` (+1868) → `sLdT.lightmap BSP references[i]` (index = `structure bsps`) → `Lbsp` | 1-h4 §3.1 |
| 6. Cluster palettes | `scenario cluster data[bsp]` (+1424) is dirty in 260 of 280 rows: each cluster takes the **nearest stored centroid's** values; none → −1 (the scenario default `cfxs` applies) | 2-h4 §9 |
| 7. Placements | Types 0…15, block order, two passes. Global: `startup`, not `not automatically`, not `pvs bound`. Zone set: the rest whose `can attach to bsp flags` meets the active BSPs; computed from `bsp policy` (+54): `manual bsp placement` → `manual bsp flags`; `default` → `origin bsp index` (+112) or'd with a geometric test for fixed types, the geometric test alone for mobile ones. Children then snap to their parent's marker. No difficulty bits | 2-h4 §1.1–1.4 |
| 8. Not in a still view | `never placed`; NONE palette or `type`; `not automatically` (script-created); AI (0 of 540 campaign squads `initially placed`); ordnance; flock boids. `pvs bound` objects exist while one of their clusters is active *[X]* | 2-h4 §1.2, §11 |
| 9. Multiplayer | Definitions in `map variant palettes` (+708) are created through the default map variant; most are mode markers. Default view: hide spawn flag `hide unless megalo required` (401 of GV's 657) and definitions flagged `only visible in editor`. **Forge**: a canvas places no pieces; shipped Forge maps are variant files the kit lacks | 2-h4 §1.7, §14.3 |

A still view shows structure with prefabs, sky, placed and `smet` objects (corpses included), decorators, decals, Dynamic lights, marker effects, flares and cones (2-h4 §11).

**H2A:** every placement element with multiplayer data is 4 bytes longer (read by definition); merges identical (h2a §2, §3.5–3.6).

## 4. Shader generation work list

Today (00 §4): `mat ` only, the technique's `skinned` pass only; entries `albedo`, `static_probe`, `single_pass_single_probe`, `shadow_generate`, camo, decorators. The corpus dump (README log) translated `static_per_pixel`, `static_per_vertex` and the single-pass entries on `world`, `rigid`, `skinned`. Structure meshes are `rigid` and `world` (1-h4 §3.6).

| Shader | Vertex passes | Status | Ref |
|---|---|---|---|
| 1 `albedo`, 8 `static_probe`, 13 `shadow_generate` | world, rigid | *Extend* (pass choice) | 1-h4 §2.4, §12 |
| 2 `static_per_pixel`, 7 `static_per_vertex` | world, rigid | *Extend*: translate today, never compiled or fed | README; 1-h4 §2.4 |
| 3–6, 34–37 (refinement, analytic, floating shadow, simple, AO) | world, rigid | *New*; same file (`entrypoints\static_lighting.fxh`); whether they translate is not in the reports | 1-h4 §2.4, §12 |
| 10, 11 object lightmap | rigid, skinned | *New* | 2-h4 §2.7 |
| 21–23 single pass (31–33, 24) | world, rigid | 23 *exists*; 21 / 22 *extend*: transparent structure parts | 1-h4 §2.2, §2.4 |
| 25 spotlight; 28 / 29 volume fog *[inferred]* | world, rigid | *New* | 2-h4 §8.4; 1-h4 §5.5 |
| Water entries 2 / 3 | type 18 | *New*; reads a structured buffer | 1-h4 §8; 00 §4 |
| Decal materials (`decals\base`, …) | flat_world, world | *New* | 2-h4 §7.2 |
| Sky | rigid | None needed: ordinary materials (`srf_constant` and kin) | 2-h4 §4, §14.7 |
| Explicit 128 (table + apply), 56, 25 + 39, 209, 144, 52, 212 | – | *New* (none is in 00's list) | 1-h4 §5, §12 |
| Explicit 187 / 204 | – | *Extend*: technique = gobo·1 + shadow·2 + spot·4 + specular·8 | 2-h4 §8.4 |
| Decorators 47, 70–73, 82, 203 | type 15 | *Extend*: stage; per-cluster sun (`−Lbsp +36`, mean intensity/π), per-block bounds, LOD vector, wind | 2-h4 §6.3 |
| Shadow apply 53, 76–79, 84, 86, 87, 161; blur 85; stipple 45 | – | *Extend*; stipple *exists* for decorators | 2-h4 §3.2, §12 |

**The un-lightmapped case.** With no valid lightmap (or mesh flag 0x4000, or no UV buffer) the entry follows the mesh's `lighting policy`. Every sampled sbsp mesh has `vertex color` → entry 17, which no kit shader compiles (nor 12, 14, 16, 20, 38–40): by the code the part is not drawn in the lit pass. That covers 11 stale-checksum and 9 bitmap-less level `Lbsp`, `m05_prologue`, `m95_epilogue` and 60 `exclude` records. A usable picture is a chosen deviation: `static_probe` under the default-lighting constants (1-h4 §2.4, §11, §14 q1).

| Feed | Values | From | Ref |
|---|---|---|---|
| Frame | Exposure pair; G-buffer and shadow-mask textures; atmosphere constants and fog table | Chosen `cfxs`; blended `fogg` | 1-h4 §1.2, §5.2 |
| BSP | Six lightmap textures, `ps_lightmap_sharpen_falloff` (`rasterizer_globals.material textures[0]`), two per-vertex arrays; `ps_bsp_lightmap_compress_constant_1/2`, `vs_bsp_lightmap_compress_constant`; `ps_bsp_lightmap_scale_constants` (.y = `aulp +132`, else 0.3); sun direction, intensity, sharpening, `.w` = 0 | `Lbsp` +20…+48, +304; `structure bsps[i]` +104, +184 | 1-h4 §3.3–3.4 |
| Instance | Matrix, compression; lightmap UV buffer; `vs_mesh_lightmap_compress_constant.z`; analytic light (5 vectors, 3 bools); probe SH and vMF | `Lbsp.instances[i]`, `Lbsp.probes`, `stli` | 1-h4 §2.4, §3.4 |
| Object | vMF ×4, SH ×8 (scaled by confidence; `[7].w` gates the lobes), the sample BSP's sun, analytic light, floor 0.3 | The sampler | 2-h4 §2.6 |

**H2A:** entry, explicit-shader, vertex-type and stencil-mode numbers are unchanged, but 93 of its 369 `material_shader` paths are not Halo 4's (64 `srf_pbr*`, 12 sky shaders, `water_io`) and 181 of Halo 4's are absent. Nothing shader-side can be checked without tags (h2a §0, §3.10–3.11, §5).

## 5. Builders to port

| Builder | In → out | Size (my guess) | Ref |
|---|---|---|---|
| Child-scenario merge | Root + children → one scenario, indices remapped. `BlockMerge` and the fix-up *[X]* | M | 1-h4 §10.5 |
| `structure_meta` merge | `smet` → placements, names, flags, attached blocks, air probes. `CopyMarkers` *[X]* | S–M | 2-h4 §1.5, §8.6 |
| Prefab merge | References + prefab sbsps → merged instances, meshes, compression infos, materials (by group and name). Simulated: 186,198 of 186,198 `Lbsp` records match over 217 BSPs | M | 1-h4 §10.3 |
| Validity + entry choice | sbsp, `Lbsp` → valid?; entry per part / instance | S | 1-h4 §2.4, §3.2 |
| Buffers from raw vertices | `Lbsp.imported geometry` raw vertices / indices, compression infos, per-instance UVs → streams. blam-tags' `extract_render_geometry_meshes_at` applies `compression info[0]` to every mesh and `extract_per_instance_lightmap_uvs` has no caller (01); the `Lbsp` copy needs each mesh's own *[digest]* | M | 1-h4 §3.6, §11; 01 §A2–A3 |
| Cluster-data match | Centroids, cluster bounds → atmosphere and camera-fx indices | S | 2-h4 §9 |
| Atmosphere; camera fx | Palette, dumplings, camera → blended fog, table constants; `fogg` and `cfxs` postprocess; source choice | M; S | 1-h4 §5.1–5.2, §7.1–7.2 |
| Placement creation | Merged scenario, zone set → objects; BSP attachment (geometric body not read); parenting; MP filter; model fade distances | M | 2-h4 §1, §12 |
| Object lighting sampler | Object → sample: named probe → near probes → ray to a lightmapped surface (**CPU point-sample of the lightmap textures**; per-vertex interpolation; `Lbsp.probes`) → air probes (6 nearest of the nearest probe's name, 1/d³; lobes derived from SH) → blend, confidence, hemisphere removal. Needs collision ray casts | L | 2-h4 §2.2–2.6 |
| Decorator rebuild | Placements → `adjust`, collision-BSP leaf → cluster, 3-level grid blocks, 16-byte records, bounds; **ten rays per placement** through the same sampler plus the surface's diffuse colour → RGBk light and sun byte | L | 2-h4 §6.1–6.2 |
| Decal projection | Decal + `decs` → ray, collision triangles in a sphere, cull angle, 6-plane clip, UVs; random radius and sprite | M | 2-h4 §7.1 |
| Dynamic lights; water | `stli` instance → light (forward = −`up`, up = `forward`); raw water data → 192-byte records | S; S | 2-h4 §8.2; 1-h4 §8.1 |

Material postprocess is already ported (1-h4 §11).

**Definitions traps.** `Lbsp` +296…+315 is in the wrong field order in the JSON (the engine reads material count +296, extra meshes +300, width / height shorts +304 / +306): read by offset (1-h4 §3.1; H2A the same, h2a §3.3). Decorator placement bytes +72…+79 are shorts bsp, cluster, block, and stale (2-h4 §6.1). `decal_system` files use 6 embedded layouts: read by name (2-h4 §7.2).

## 6. Renderer requirements

| Need | Figure | Ref |
|---|---|---|
| Counts | M60, all 27 BSPs: 5.9 M triangles own + 14.6 M prefab; 12,629 parts + 15,375 prefab references; heaviest zone set 3.1 M. The engine draws one call per part per instance: batch by definition. 1,031 placements; 68,437 decorators (kit max 210,876 in one child); ≤ 500 lights a view; 785 shaders, 1,080 bitmaps | 02 §2, §3, §5; 2-h4 §8.3 |
| Memory | M60 structure + lightmap tags 2.45 GB; parse about 10 s on one thread; peak RSS 7–14× file size. Load by zone set, decode and drop; a valid lightmap needs only the `Lbsp` vertex data | 02 §5; 01 §A8; 1-h4 §10.6 |
| Textures | BC3 and BC5 2D arrays to 1,792², compressed and unscaled (today: 8-bit RGBA capped at 1,024); a8; r16g16; an 8,060-wide 2D; an r5g6b5 array fetched in the vertex stage; 16³ 3D LUT; cubes | 1-h4 §3.6; 00 §5.2 |
| Targets | R11G11B10F, RGBA8 sRGB, R10G10B10A2, D32F + S8 reversed-Z, RGBA16F, RG16F, R16G16_UNORM. wgpu features: `RG11B10UFLOAT_RENDERABLE`, `DEPTH32FLOAT_STENCIL8`, `TEXTURE_FORMAT_16BIT_NORM`, `TEXTURE_COMPRESSION_BC`. R10G10B10A2 targets in wgpu: not in the reports | 1-h4 §1.2; 03 §3.2 |
| Per-draw constants | Section 4's instance and object sets; today's frame values take no per-draw input | 00 §4, §11 |
| Samplers | Halo 4 fragment stages: median 8, max 20 textures; 24 exceed 16. Metal allows 16 samplers: sharing them clears all 7 refused passes; Apple GL has 16 units in all | 03 §3.3.4, §3.3.7; 3-wgpu-proof §1 |
| Vertex index | Per-vertex lighting and water read by `SV_VertexID` → `gl_VertexIndex`. wgpu's includes the draw's base vertex, D3D's does not *[digest; not in the reports]* | 03 §3.3.5; 1-h4 §3.5 |
| Stencil | Bits 0–3 stipple pattern, 4–7 a per-draw value (meaning unread); mode 9 marks single-pass pixels, 25 composites, 10 / 29 decals. wgpu: reference dynamic, masks and ops in the pipeline | 2-h4 §12, §7.2; 03 §3.4 |
| Shadows | Per-caster maps 16–512 px, budget 4 × BSP scale; blobs; one 512² map per shadowed light | 2-h4 §3.2, §8.4 |
| Transparents | Material sort layer and offset; sort point = instance position or the part's `part sorting position`; opaque no-fog materials on layer 2; shadowed transparents in stages 6 and 13; fog and cone elements in the list; decals unsorted | 1-h4 §2.2; 2-h4 §7.2 |
| Backend | wgpu: compute and storage buffers (water) yes; occlusion queries boolean; 149 s cold for 1,151 pipelines. Apple GL 4.1: no compute, base instance or 0..1 clip depth | 03 §0, §5.1 |

## 7. Corrections to what Baboon does today

| Today | Engine | Ref |
|---|---|---|
| A scenario draws each sbsp's own geometry, instances baked into one buffer, on the object path | The `Lbsp` copy with prefab instances (71% of M60's triangles), per-instance matrices, lightmapped entries | 00 §1.3, §3.3; 1-h4 §0 |
| Exposure, curve, bloom copied from `m80_cam_fx_global` | Chosen per parameter from cluster, scenario, globals; the 0.669 scale is confirmed | 00 §3.4; 1-h4 §7 |
| Decorators draw in the lit loop under one light | Stage 5 into albedo, composited by explicit 144; per-placement light and sun byte | 00 §3.4, §6; 2-h4 §6 |
| Shadow light straight down, one 264² map | Direction from the sample, at most about 66° from vertical; scenery casts none; weapons and crates blob | 00 §3.3; 2-h4 §3 |
| Lights: no gobo or shadow | Both exist, and forward spots; `Area` and `Sun` become points | 00 §6; 2-h4 §8.3–8.4 |
| Albedo, normal, accumulation RGBA16F; depth 24-bit `LESS` | 8-bit sRGB, 10-bit, 11/11/10 float; reversed-Z float | 00 §3.1–3.2; 1-h4 §1.2 |
| Objects always drawn | Cut at `disappear distance`, stippled from `begin fade` | 2-h4 §12 |
| Default lobes, cleared SH, floor 0.3 | Confirmed exact when no active BSP has a lightmap; the sky takes the cleared (black) sample | 2-h4 §2.9, §4 |
| H2A tags route through the Halo 3 pipeline | An H4-family build | 00 §12; h2a §0 |

**Round 2 over round 1:**

1. Cluster data: nearest centroid, not direct index; 111 clusters' camera fx change (2-h4 §9 over 1-h4 §11, §7.1).
2. The `structure_meta` merge was missing from 1-h4 §10.7 and §11; it supplies the attached flares of 1-h4 §4.3 (2-h4 §8.6).
3. GV has 812 decorators, not 1,144 (a stale `decorator count`); Valhalla 26,748, not 26,646 (2-h4 §14.4, §6.1).
4. Only Dynamic `stli` instances become lights; the MCC light and decorator builders are located (2-h4 §8.2, §6.1 over 1-h4 §9.4, §14 q10).
5. The sky's depth state is read, not inferred (2-h4 §4 over 1-h4 §4.2).
6. Objects read `Lbsp.airprobes`; their floor is always 0.3, `aulp +132` being structure-only (2-h4 §2.4, §2.6 over 1-h4 §3.4, §3.7).
7. SSAO and cloud shadows: every request traced (2-h4 §3.4 over 1-h4 §14 q9).

**Contradictions left:** `bsp specific cubemap` set on 154 entries (1-h4 §10.4, later) or 95 (02 §6): immaterial. Prefab BSPs 2,676 (1-h4, 02) or 2,624 (2-h4 §1.5). Dynamic lights 1,516 (2-h4 §8.1) or 1,492 (§14.5): different sets.

## 8. Open questions and risks

**Must settle before building**

| # | Question | What settles it | Ref |
|---|---|---|---|
| 1 | The MCC surface sampler (`c_geometry_sampler::sample`, M 0x1404F4660) does not decompile; its rule is from about 40% of the 360 body, "enough to state the rule, not to port it". Object surface lighting and all decorator lighting rest on it; the hemisphere-removal and SH → lobe helpers are unread | Read the MCC disassembly and 360 `sample_lightprobe_textures`; or accept air probes alone (SH only, against lobes + SH) | 2-h4 §15 |
| 2 | What an un-lightmapped part shows; never seen running, and a load step might rewrite the mesh policy | Read `sub_1408CBA40`; run one stale BSP in the tools build | 1-h4 §14 q1 |
| 3 | Merge order and unread parts: `smet` merge before or after the child merge *[asm call site only]*; MCC `BlockMerge`; fix-up of root elements. Checked on one tag fact | Read them; simulate names and flags on two levels | 1-h4 §14 q2; 2-h4 §15 |
| 4 | Signedness of the DXN direction map *[inferred]* (blam-tags already picks `DxnSnorm` on PC) | One decoded picture | 1-h4 §14 q6; 01 §A4 |
| 5 | wgpu has drawn nothing; nothing ran on Windows. `3-wgpu-proof.md` (in progress at 15:17) compiles all 1,196 corpus pipelines after three fixes; its drawn comparisons are pending | That report | 03 §6; 3-wgpu-proof §1 |
| 6 | Memory: parse at 7–14× file size against 2.45 GB | Measure one zone set | 01 §A8 |

**Settle when that phase is built**

| Phase | Question | Ref |
|---|---|---|
| Placement | Geometric BSP test; marker attach transform; variant and change-colour application; the multiplayer "no sample" bit; `hide unless megalo required` with no variant; zone ownership when `origin bsp index` is −1 (70% of M60) | 2-h4 §15 |
| Object shadows | MCC generate / apply bodies; shadow type 1 (machines); whether the sun occlusion query resolves | 2-h4 §15 |
| Atmosphere, single-pass | Patchy-fog sheet constants (do not decompile); atmosphere index −1 (code: palette 0); the stencil that marks single-pass materials | 1-h4 §14 q3, q4, q11 |
| Decorators, decals | The load flag that resets indices; gate `sub_1408A9A50`; stencil modes 9 / 10 / 29; the engine's `rand()` | 2-h4 §15 |
| Water, post | Clip-space y flip; feeding the vertex stage without compute; the auto-exposure meter; an empty `reflection_map`'s default | 1-h4 §14 q7, q14; 2-h4 §15 |
| Scope | "Dead" features rest on the tools exe; the retail MCC DLL and the Forge baker are unread | 1-h4 §14 q9, q15; 2-h4 §2.8 |
| H2A | No tags: shaders, `Lbsp` contents and the prefab merge are unverified on data | h2a §5 |

## 9. Suggested build order

Sharing notes follow the README log's summaries of the other games.

| # | Step | Needs | Shared with |
|---|---|---|---|
| 1 | Scenario model: typed readers, child merge, `smet` merge, zone-set pick | – | The slot; H3, ODST and Reach merge resource tags instead |
| 2 | BSP assembly: prefab merge, validity, buffers from `Lbsp` raw vertices with instance transforms and lightmap UVs | 1 | Lightmap-tag geometry from raw vertices: Reach, H3, ODST. Prefabs: H4 / H2A only |
| 3 | Renderer core: instanced draws, per-draw constants, engine target formats, reversed-Z, free camera, compressed array uploads | – | All gen3 |
| 4 | World and rigid passes; albedo; lit entries 2, 7, 8, then 4–6, 34–37; the unlit deviation | 2, 3 | Reach (per-pixel / per-vertex / probe, dual vMF) |
| 5 | Cluster-data match → camera fx, exposure, composite | 1 | Cluster index copy: Reach, H3 |
| 6 | Sky through the object loop | 3, 5 | Reach, H3 |
| 7 | Atmosphere blend and the screen fog pass | 5 | Reach (256² table); H3 fogs per vertex |
| 8 | Placements: gates, BSP attachment, devices at rest, MP filter; objects under default lighting | 1, 3 | Object draw; gates differ per game |
| 9 | Object lighting: air probes, then the surface ray and CPU lightmap read | 4, 8, risk 1 | – |
| 10 | Transparent structure parts, stage 12, volume and patchy fog, marker effects, flares, cones | 4, 7 | – |
| 11 | Dynamic `stli` lights with gobo and shadow | 4 | – |
| 12 | Decorators: rebuild, ten-ray light, stage 5 | 9 | Ten-ray bake: H3; stale indices: Reach |
| 13 | Decals: collision projection | 9 | Run-time rebuild: H3, CE |
| 14 | Water, unsubdivided | 4 | – |
| 15 | Object shadows, distance cut, stipple, imposters | 8 | Stipple: ODST |
| 16 | H2A: a route, its shader set, placement sizes | Tags | – |
