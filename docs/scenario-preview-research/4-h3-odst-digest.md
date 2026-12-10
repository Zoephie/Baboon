# 4 — Halo 3 digest, ODST differences inline

Folded from `1-h3-level.md`, `2-h3-placed.md`, `1-odst-level.md`, `2-odst-placed.md` and rounds `00`–`03`.
Pointers: `(1-h3 §x)`, `(2-odst §x)`, `(00 §x)`; parts D/C/B/E/A of `1-h3-level.md` are its §5/§7/§8/§9/Appendix.
Facts are `[read]` in the reports unless marked `[tag]`, `[inferred]` or "not in the reports". † = a comparison
this digest draws between two reports. sbsp = `scenario_structure_bsp`, Lbsp = `scenario_lightmap_bsp_data`,
sLdT = `scenario_lightmap`, skya = `sky_atm_parameters`, cfxs = `camera_fx_settings`, T = MCC `tool.exe`.
The ODST reports compare with Ares (old Halo 3), not `halo3.dll`: see §10.

## 1. What a level is made of

| Element | Source tags, blocks, fields | Loose kit tags | How it draws |
|---|---|---|---|
| Structure clusters | sbsp `clusters[]/mesh index`, `render geometry/meshes[]/parts[]`, `materials[]/render method` | Geometry only as `per mesh temporary[]/raw vertices`, `raw indices`: build buffers | Albedo stage, entry `albedo`; static lighting, entry `static_per_pixel` rewritten per part; vertex type `world` (1-h3 §2.2–2.5) |
| Instanced geometry | sbsp `instanced geometry instances[]` (transform, `flags`, `lightmapping policy`, `lightmap texcoord block index`, `cubemap 0 bitmap index`), definitions, cluster-mesh `instance buckets` | Ready; 93% of drawn triangles (**ODST:** 87%) | Same stages, vertex type `rigid`, instance matrix + definition compression; entry from the Lbsp `instances[]` record; stipple fade; `not for render` skipped (H3 only) (1-h3 §2.3–2.6; 02 §3) |
| Lightmap, per pixel | scenario `new lightmaps` → sLdT `per-pxiel lightmap BSPs[]` → Lbsp `lightprobe texture reference` (BC3 array, depth 8), `dominant light intensity texture reference` (depth 2), `compression vectors[0,2,4,6,8].i`; UVs in Lbsp `imported geometry` raw vertices and `per_instance_lightmap_texcoords[]/texture coordinates[]` | Ready `[tag]`; one atlas per BSP | `static_per_pixel`; `sample_lightprobe_texture`: 4 SH terms + dominant colour, direction derived (1-h3 §3.2–3.3, §3.9) |
| Lightmap, per vertex | Lbsp `bsp per-vertex data[]/lightprobe data[]` (15 halves a vertex) via `instances[]/pervertex block index` | Ready as halves; feed as decoded values `[inferred]`. The `per-vertex lightmap BSPs` set is absent (H3 129 of 129; **ODST** 129 of 161, h100's three stale) | `static_per_vertex`, `TEXCOORD3–7` (1-h3 §3.4, §3.9; 02 §6.7). **ODST:** cache packing read: 5 × RGBA8 signed RGBE (2-odst §3.5) |
| Single probe, PRT, no lightmap | Lbsp `probes[]` via `instances[]/probe block index`; mesh `per_mesh_prt_data`; sky render model `default lightprobe r/g/b` | Ready | `static_sh`, or `static_prt_*` for `single-probe` instances with a PRT stream; default lighting for unlightmapped BSPs and cluster `shader_foliage` parts (1-h3 §2.3, §3.5–3.6) |
| Sky | scenario `skies[]` (`sky` scenery, `active on bsps`); cluster `scenario sky index`; `zone set pvs` | Ready; `active on bsps` is rebuilt by the attach pass; guardian's PVS is stale | An ordinary object with `shader` materials, world space, scale 1; albedo, static lighting, transparents (sort +100000); first visible sky only (1-h3 §4; 2-h3 §1.7) |
| Sun | last `sky lights[]` element of the sky render model (`intensity × solid angle × 0.2`), or the skya setting's `Pitch`/`Heading`/`Color`/`Intensity` under `Override Real Sun Values` | Ready | Feeds decorators and atmosphere only; lightmapped surfaces use the lightmap's dominant light (1-h3 §3.7, D.3.2) |
| Atmosphere | scenario `atmospheric` → skya `atmosphere settings[]`; scenario `scenario cluster data[bsp]/atmospheric properties[c]/type` → `atmosphere[]/Atmosphere Setting Index`; render method `shader flags` (`use custom setting`, `don't fog me`) | Rebuild β vectors (T `0x140A86270`) and the cluster palette copy (T `0x140938200`) | Per vertex in every lit vertex shader; 7 `float4` per view, weighted over nearby clusters; no screen pass (1-h3 D.0–D.4, D.8; 2-h3 §8). **ODST:** scripted `atmosphere_fog_override_fade` (1-odst §4.5) |
| Patchy fog | skya `Fog Bitmap`, sheet fields; settings flagged `Patchy Fog` | Ready | One screen quad, explicit shader 56, sorted with transparents (1-h3 D.5). **ODST:** no soft fade; throttle flag `disable patchy fog` (1-odst §3, §4.1) |
| Water | cluster parts with `part flags` `is water surface` and a `shader_water`; `raw water data[0]/{raw water indices, raw water vertices}` | Rebuild the two water streams | After opaque; entry `static_per_vertex`, vertex type `water`; MCC draws an instanced 136-vertex patch per triangle; refraction from a scene copy + depth (1-h3 B.1–B.6) |
| Decals | scenario `decals[]`, `decal palette[]` → `decal_system` `decals[]` (embedded `shaders\decal` method) | Rebuild sbsp `runtime decals`, per-decal runtime fields, the mesh | Mesh walked over collision surfaces; pass 0 into albedo (+ normal), pass 1 after static lighting; stencil ≠ 32 (1-h3 E.1; 2-h3 §6). **ODST:** flag `draws only in vision mode` |
| Decorators | scenario `decorators[0]/sets[]` (`decorator_set`, `placements[]`) | Rebuild groups, 16-byte instances, baked light | First draw of albedo; explicit shaders 47/70–73/82; instanced strips; stencil 32; wind, cluster sun (2-h3 §5). **ODST:** stencil bit set by a later `stencil_depth_fail` quad (2-odst §6) |
| Placed objects | scenario `scenery`, `bipeds`, `vehicles`, `equipment`, `weapons`, `machines`, `terminals`, `controls`, `crates`, `giants`, `creatures`, `effect scenery`, `sound scenery` + palettes; `object data`, `permutation data` | Rebuild: resource merge, `can attach to bsp flags` | Object path. `dead` bipeds are corpses posed from `node orientations`; devices posed from `device groups`; sound scenery draws nothing (2-h3 §1, §12). **ODST:** `arg devices`, 15 types (2-odst §2.2) |
| Object lighting | Lbsp `airprobes[]`, `scenery probes[]`, `device machine probes[]`; a ray onto structure and one lightmap texel; sky probe; scenario `chocalate mountain` | Ready; needs a CPU ray + texel sampler | 9 SH × RGB + dominant light per root object; entry `static_prt_quadratic` narrowed by mesh PRT type; never `static_per_pixel`/`per_vertex` (2-h3 §2) |
| Object shadows | object `lightmap shadow mode`; throttles | Ready | Per caster: orthographic map 16–512 px, `shadow_generate`; applied as a stencilled screen prism, explicit shaders 76–79 (2-h3 §3) |
| Cubemaps | scenario `cubemaps[]`; `structure bsps[]/cubemap bitmap group reference`; cluster `cluster cubemaps[]`; instance `cubemap 0 bitmap index` | Rebuild cluster lists; the instance index is final as stored | Externs `dynamic_environment_map_0/1` + blend; clusters use list entry 0 (1-h3 E.2, §11 row 9; 2-h3 §4) |
| Lights | scenario `light volumes[]` + palette; sbsp `markers[]` + `marker light palette[]` + `marker light palette index[]`; object `ligh` attachments | Ready | Simple: ≤ 8 lights × 5 `float4` inside every lit pass. Expensive (`allow shadows and gels`, frustum): 512² shadow map + additive `dynamic_light` re-draw. `stli` lights are lightmapper-only (2-h3 §7) |
| Lens flares | `lens` attachments (sky scenery included), `light` `Lens Flare`, effect parts | Ready | After transparents; occlusion-query pixel ratio; explicit shader 46; MCC's 156-byte reflections (1-h3 E.6). **ODST:** old 48-byte layout (1-odst §2.2) |
| Effect scenery, flocks, weather, wind | scenario `effect scenery[]` → `efsc` `attachments[]`; `flocks[]`; skya setting `Weather effect`; `structure bsps[]/wind` | Ready | Looping effects; boids spawned over time; the camera cluster's weather particles; wind feeds decorators only (2-h3 §9; 1-h3 E.4–E.5) |
| Camera effects | scenario `camera effects` → cfxs; `camera fx palette` + `scenario cluster data[bsp]/camera fx properties[c]/type`; globals `default camera fx settings` | Rebuild cfxs compiled values (T `0x140C711E0`) and the palette copy | `g_exposure.x = 0.66943 × 2^stops`; bloom; `1.5c − 0.5c³`; 15/16 LUT scale (1-h3 C.2–C.6). **ODST:** a fifth source (VISR overlay); palette bloom overrides unused; no SSAO, grading, lightshafts (1-odst §4.6) |
| Screen effects | scenario `global screen effect` | Ready; defaults not read | Exposure boost, hue/saturation/gamma into the composite (1-h3 C.2.4, C.7.7). **ODST:** `tron`, blurs, `shader_screen`, VISR (structure reads as class 4), PDA (1-odst §5) |

Draws nothing: structure seams, `structure_design`, `lighting zone sets`, and in Halo 3 sbsp `environment
objects` (1-h3 E.3, E.7; 2-h3 §1.9).

## 2. The frame

Engine targets (MCC): albedo `RGBA8 sRGB`, normal `R10G10B10A2`, depth `D32F_S8` reversed-Z, accum LDR and
"HDR" (÷128) both `RGBA8 sRGB`, shadow 512² `D24S8`, bloom chain `RGBA16F` (1-h3 C.1.1). Baboon's gen3 targets:
`RGBA16F` albedo, normal, accumulation; `DEPTH24_STENCIL8` (00 §3.2).

| # | Stage, in order (1-h3 §1.1–1.2) | Targets | Baboon today (00 §3.2–3.3, §6) |
|---|---|---|---|
| 0 | View setup: camera cluster, atmosphere weights, water list, camera FX, simple-light list, stipple, decal submit | — | new |
| 1 | Albedo: decorators → objects → structure → sky → decals pass 0 | albedo + normal, depth write | `albedo_pass`, `albedo_decals` for one object; structure, sky, scenario decals new; decorators draw in static lighting |
| 2 | Static lighting: copy albedo → LDR; opaque effects → objects → structure → sky → decals pass 1 | LDR + HDR, depth read | `static_lighting` for objects; lightmapped entries, sky, decals new |
| 3 | Object shadows | shadow map; stencil; blend into LDR/HDR | one map over the preview bounds, hand-written apply |
| 4 | Expensive lights: shadow map, additive re-draw | LDR/HDR additive | additive pass for every light, no shadow |
| 5 | Water, after a scene copy | LDR; read-only depth | new |
| 6 | Transparents: sky transparents → effects → sorted structure parts, object parts, patchy fog | LDR/HDR blend | `blended_transparents` with sort layers; structure sort points, patchy fog new |
| 7 | Distortion; lens flares | LDR | exist |
| 8 | Post: bloom threshold (HDR + LDR) → three levels → composite → FXAA | display | bloom and composite exist, constants hard-coded |

Skippable: SSAO after albedo (off unless scripted), weather occlusion, first person (1-h3 C.4, D.7).
**ODST:** same order, no SSAO; the `stipple` fade pre-pass is enabled from view start to the end of static
lighting; VISR, screen shaders and blur run in the HUD stage (1-odst §4.1).

## 3. Loading rules

| Rule | Detail |
|---|---|
| Placements: resource tags win | For each of 19 types in `scenario resources[0]/new split resources[0]` whose tag exists, its blocks replace the inline ones; remap its own `names`, `editor folders`, `structure references`; per-BSP layer resources append. Halo 3: tools do this, the game reads a cache. **ODST:** the game build does it too (2-h3 §1.8; 2-odst §2.1) |
| Geometry: the Lbsp's copy | Lbsp matched on `bsp reference index`; valid when `structure BSP import checksum` = sbsp `import info checksum`, mesh counts match and both bitmap references are set → draw Lbsp `imported geometry` (vertex counts differ from the sbsp's); else the per-vertex set; else sbsp geometry, default lighting. Materials, clusters, instances stay the sbsp's (1-h3 §2.1, §3.9) |
| Inline sLdT `lightmap BSP's` | **ODST:** no game function reads it, and 17 kit lightmaps keep their data inline (two have no Lbsp at all) → unlit unless an unseen upgrade exists. H3 kit: 3 test levels; an inline reader is not in the reports (1-h3 §3.1; 2-odst §13; 02 §6.6) |
| Zone sets | `zone sets[]/bsp zone flags`; ≤ 16 BSPs; every active BSP draws. Default: first zone set, or all BSPs `[inferred]`. **ODST:** h100 holds ≤ 3 of 11 in a set (1-h3 §10; 02 §6.15) |
| Placement flags | By option name: files carry 12 options, the binaries test 9 bits (2-h3 §1.0) |
| Created | Types 0→13 in block order, then parents. Skipped: `not automatically`, `never placed`, palette NONE, no BSP shared with `can attach to bsp flags`. No difficulty test. `pvs bound`: create directly, as the editor does (2-h3 §1.3, §13.7) |
| BSP membership | Computed: BSPs holding the bounding-sphere centre or touched by the sphere, plus the origin BSP or `manual bsp flags`; children follow the parent (2-h3 §1.7) |
| Multiplayer | Only scenario placements; `mv … palette` blocks create nothing. Hide definitions flagged `only visible in editor`; filter by `game engine flags`, `game engine symmetric placement`, `not initially placed` (2-h3 §1.10) |
| A static view shows | Automatic placements, sky, decals, decorators, lights (`not automatically` ones too; not `lightmap type` = lightmaps only without a flare), effect scenery, flocks, devices at rest (2-h3 §7.1, §9.1, §12) |
| It does not show | Squads (only `initially placed`: 0 of 535 measured), `not automatically` objects, cinematic and script-created objects (2-h3 §10). **ODST:** 7 of h100's 1,618 scenery are automatic: the hub is nearly empty (2-odst §2.5) |
| Layouts, memory | Loose tags embed older layouts (cfxs × 4, skya, `light`): read by name. A parsed sbsp peaks at 7–14 × file size: decode and drop (1-h3 A.0; 01 A8) |

## 4. Shader generation work list

Today only the skinned vertex type is compiled outside tests, for `albedo`, one lit entry, `static_prt_*`,
`shadow_generate`, `dynamic_light` (00 §3.3, §4). The harness already translates `static_per_pixel` and
`static_per_vertex` for `shader`, `custom`, `halogram`, `foliage`, `terrain` on that type (README log).

| Family × entry × vertex type | Status | Feeds and their source |
|---|---|---|
| `shader`, `terrain`, `halogram`, `custom`, `foliage` × `albedo`, `static_sh` × `world`, `rigid` | extend | per instance: matrix, compression; per part: probe or default SH in `p/v_lighting_constant_0..9`, dominant light (1-h3 §2.4, §12) |
| same × `static_per_pixel` × `world`, `rigid` | extend; fix the `TEXCOORDn_centroid` naming gap (15 passes refused by wgpu) | stream `TEXCOORD1`; per BSP: two BC3 arrays, `p_lightmap_compress_constant_0..2`, `…_using_dxt`; albedo and normal targets (1-h3 §3.2; 03 §3.3.7) |
| same × `static_per_vertex` × `rigid` (`world` only with a per-vertex Lbsp set) | extend | per-instance stream `TEXCOORD3–7` (1-h3 §3.4) |
| same × `static_prt_*` × `rigid` | extend | PRT stream from `per_mesh_prt_data` (1-h3 §2.3) |
| `vertex color lighting` | new, low need | `TEXCOORD3`; guardian's sbsp vertex colours are zero `[tag]` (1-h3 §2.5, A.5.6) |
| same × `shadow_generate`, `dynamic_light` × `world`, `rigid` | extend | shadow projection; one light's five vectors (2-h3 §7.3) |
| every lit entry | extend | per view: 7 atmosphere vectors, `g_exposure`, `g_alt_exposure`, simple lights (640 bytes); per render method: custom fog set; per cluster, instance, object: cubemap pair + blend (1-h3 D.3.3–D.3.4, C.1.2, E.2.3) |
| `water` × `static_per_vertex` × `water` | new in production | scene copy, depth (`Load`), lightprobe array, inverse view-projection, four bools; vertex texture fetch for `global_shape = paint` (13 of 28 kit shaders) (1-h3 B.4, B.6.2) |
| `decal` × `default` × `world`, `flat world` | extend | `sprite`, `pixel_kill_enabled`, `fade` (1-h3 E.1.6) |
| Sky | exists | ordinary `shader` on object vertex types, with the fog flags (1-h3 §4) |
| Explicit `patchy_fog`, `shadow_geometry`, `shadow_apply_*` | new | 1-h3 D.5.4; 2-h3 §3 |
| Explicit decorators, lens flare, post chain | exist | whether decorator variants 70–73, 82 and the post shaders are translated today: not in the reports |
| **ODST:** `stipple` (18) on every family; externs by name (shifted from 19); `static_per_pixel_ps` reads `TEXCOORD6_centroid`; `shader_black` | new | `stipple_threshold`, dither bitmap at slot 19 (1-odst §2.2, §3, §4.2) |

Missing stage or source: tessellation is not needed (MCC's tessellation entry draws nothing); the fallback is
the source's plain per-vertex path, `PC_WATER_TESSELLATION` undefined, displacement off (1-h3 B.6). Halo 3's
stencil dither shader was not read (1-odst §7.9). wgpu occlusion queries are boolean; a fallback for flare
brightness is not in the reports (03 §3.3.5).

## 5. Builders to port

Sizes are this digest's guesses.

| Builder | Inputs → outputs | Size | Rule |
|---|---|---|---|
| Resource merge | resource tags → scenario blocks, indices remapped | M | T `0x140927010`; 2-h3 §1.8; 2-odst §2.1 |
| Cluster palettes | `scenario cluster data` (`bsp checksum`, `cluster centroids`) + six palettes → cluster `atmosphere index`, `camera fx index`, `weather`; direct index, or nearest centroid when stale | S | T `0x140938200`; 2-h3 §8.2 |
| skya postprocess | defaults, clamps → four β vectors | S | T `0x140A86270`; 1-h3 §5 notes 1–3, D.3.1 |
| cfxs postprocess | log2 brightness, fixed fills (self-illum scale 0.3) | S | T `0x140C711E0`; 1-h3 §7 note 1, C.2.5 |
| Cluster cubemap lists | scenario `cubemaps[]` + BSP point query → `cluster cubemaps[]`; bitmap index = running count per BSP | S | T `0x140AB84B0`; 1-h3 §11 row 9; 2-odst §5 |
| Runtime decals, decal fields | scenario decals, origin + 0.1 × up, cluster bucket; option names → pass, flags, aspect; fade (0, 0) → (10, 15) | S | T `0x140ADB9C0`, `0x140A87A20`; 2-h3 §6.1–6.2 |
| Decal mesh (run time in the game) | collision ray, surface walk, fold, weld | L | 1-h3 E.1.3 |
| Decorator bake | placements → groups, instance buffer, mesh ranges | M | T `0x140935DF0`; 2-h3 §5.2–5.3 |
| Decorator light | 10 rays, lightmap SH + bounce, hit albedo → RGBE | L | T `0x140C4BE80`; 2-h3 §5.3 |
| BSP attachment flags, sky `active on bsps` | leaf test, sphere against collision | M | T `0x140D27C30`; 2-h3 §1.7 |
| CPU lightmap sampler (objects, decorators) | collision hit → `structure surface to triangle mapping` → UV → one texel → SH + bounce | L | 2-h3 §2.2–2.3 |
| Buffers | raw vertices and indices, per-instance UVs, per-vertex probes, PRT, water streams | M | 1-h3 §11 rows 1–3, 18; B.6.1 |
| Small fills | bitmap sizes from dimensions; `object names[]` type; `light` field of view degrees → radians `[inferred]` | S | 1-h3 §11 row 19; 2-h3 §13.6–13.7 |

Five of these need a BSP point query (leaf → cluster) and a ray against structure and instance collision.
01 lists no such API in blam-tags: not in the reports.

## 6. Renderer requirements

| Topic | Requirement |
|---|---|
| Scale | `040_voi`: 9 BSPs, 2.67 M drawn triangles (0.80 M unique), 6,573 instances of 1,000 definitions, 15,408 parts, 1,719 placements, 60,946 decorators, 1,493 decals, 571 shaders, 1,122 bitmaps (442 MB), 513 MB of level tags. Kit maxima: 3.44 M triangles, 108,060 decorators. **ODST** `h100`: 2.83 M, 9,519 instances, 35,836 parts, 3,934 placements, 4,913 decals, 1,071 MB (02 §2, §3, §5) |
| Engine caps | 512 cluster parts, 2,048 instance parts a frame (**ODST** 1,536); 448 + 256 decal systems; 50 visible lights; 384 object render states. The engine does not hardware-instance structure; unique meshes are far fewer than instances (1-h3 §2.2, E.1.2; 2-h3 §2.1, §7.3; 1-odst §4.11; 02 §5) |
| Textures | BC3 2D arrays (8 and 2 layers, linear, no mips, 4²–1536²); BC3 cubes with partial mip chains, alpha × 256; water arrays sampled as looping volumes; two 16³ LUTs (H3). Upload compressed: today all decode to RGBA8, 2D capped at 1,024 (1-h3 §3.9, A.8, E.2.4, C.4; 00 §5.2) |
| Constant sets | Per view, BSP, cluster, instance, render method, object (10 SH vectors to both stages), decorator group (§4). `Nodes[771]` is 12,336 bytes a vertex stage today (03 §3.3.4) |
| Stencil | Low bits: fade dither (ref = alpha >> 3, pass when ref ≥ stencil); 32: decorators, decals test ≠ 32; 64: shadow prism; 128: first person (2-h3 §3, §5.4, §6.3, §11). **ODST:** modes 21–23 with the `stipple` pre-pass; VISR clears to 254 (1-odst §4.2, §5.1) |
| Queries | Flares need passed-pixel counts; MCC's instance occlusion queries are not needed (1-h3 E.6.2, §2.6) |
| Transparent sort | Sort layer, then distance; structure parts use `transparent sorting index` → `part sorting position`, transformed per instance (1-h3 §2.2) |
| Shadows | Per caster in a 512² target, 5 casters by default; slope bias 1.414, bias 0.003; light maps 512², bias 0.0008 (2-h3 §3, §7.3) |
| Depth, camera | Reversed-Z float depth; decal bias slope −0.5, −0.000005 (Ares only); sky at true size (bounding radius 2,400–10,000) inside the far plane; free eye and field of view (1-h3 C.1.1, §4; 2-h3 §6.3; 00 §11) |
| wgpu | Needs `TEXTURE_COMPRESSION_BC`; corpus H3/ODST stages use ≤ 13 textures (16 samplers on Metal); stencil masks and compares are pipeline state; 1,000–2,000 pipelines a level `[inferred]`; 1,151 took 149 s cold, 0.82 s cached, on Metal (03 §3.2–3.4) |

## 7. Corrections to what Baboon does today

| Today | Engine |
|---|---|
| Decorator packing: byte 7 = type index; position rounded, clamp 65535; quaternion `round((c+1)·127.5)`; scale [0, 2]; motion float × 255; light = probe toward the dominant light, ground constant; RGBE `ceil`; fade scale 1 | `types[type].mesh`; truncated, clamp 65534; `round(c·127) + 127`; × instance scale, [0.001, 2]; raw byte (sun visibility for shader 3); irradiance along the mean hit normal × hit albedo; `floor + 1`, truncated; × `max(w/1280, h/720)` (2-h3 §5.5) |
| † Decorators draw in static lighting, sun (0, 0, 1) white (00 §3.4, §6) | First draw of albedo; sun from the cluster's sky (2-h3 §5.4) |
| Structure through the skinned object path; instance meshes copied; lightmap UVs, vertex colour, cluster and instance identity, part sort points dropped (00 §1.3) | §1 rows 1–2 |
| † Lit entry list includes `static_per_vertex`, `default`, `albedo` (00 §3.3) | Objects: `static_prt_quadratic` narrowed by mesh PRT type; model instances `static_sh`; vertex-colour meshes entry 14 (2-h3 §2.6) |
| `DEFAULT_PROBE` for an object with no level (00 §3.3) | The sky render model's default lightprobe; a never-sampled object gets no dominant light (2-h3 §2.1) |
| Both dynamic cube maps = the default cube (00 §3.4) | Cluster list, stored instance index, nearest-in-cluster for objects; never pick a nearer cube for an instance (2-h3 §4) |
| † Every light is an additive `dynamic_light` pass, no shadow (00 §3.3, §6) | Unflagged lights are in-shader simple lights; only flagged frustum lights get the pass, with a shadow map (2-h3 §7.3) |
| † One 512² shadow map over the preview bounds (00 §3.3) | Per caster, along the lighting's shadow direction (2-h3 §3) |
| † Exposure fixed 0.669; bloom constants from `globals\default`; "6-level bloom" `[agent]` (00 §3.3–3.4) | The level's cfxs after the tool postprocess; auto exposure inside the tag's [min, max]; three bloom levels (1-h3 C.4–C.6) |
| Earlier project note: absent cfxs structs take self-illum scale 1.0 | 0.3 (1-h3 C.2.5, §7 note 1) |
| ODST drawn through the H3 pipeline (00 §3.1) | Externs by name; 15 object types; `stipple` fade; albedo alpha 1; per-kit `lens_flare` and `render_method` layouts (1-odst §2.2, §3) |

## 8. Open questions and risks

**Must settle before building**

| # | Question | Settles it |
|---|---|---|
| 1 | Is there a BSP leaf query and collision ray-cast to build on? Five builders and object lighting need them | An inventory of blam-tags' collision BSP reading (not in the reports) |
| 2 | wgpu: nothing drawn or compared; flare pixel counts; 149 s cold compile; Windows and Linux untested | `3-wgpu-proof.md`; a threaded-compile measurement (03 §6) |
| 3 | sbsp `environment objects`: ignored (Halo 3 game, by offset scan) or synchronised into placements (ODST)? | Halo 3 `tool.exe`/Sapien read for a counterpart of ODST `0x1404E65F0` (2-h3 §1.9; 2-odst §2.4) |
| 4 | ODST's tool side is unread and its game database crashed mid-round: decal bake offset, decorator light, tool resource merge | Open `halo3odst_mcc_tool.exe` (2-odst §14.1, .4, .10) |
| 5 | ODST's 17 inline lightmaps | A search for a load-time upgrade; else accept unlit (2-odst §14.9) |
| 6 | What a static view shows for script-driven levels (ODST hub); whether Sapien shows `not automatically` placements | Owner's call; Sapien's GUI object code (2-h3 §14.1) |
| 7 | Decode cost and memory: 7–14 × file size, by-name vertex decode; the unmerged `object-simulator` branch | A timed `extract_sbsp_render_geometry_meshes`; a decision on the branch (01 A8–A9) |

**Settle when that phase is built**

| Phase | Question | Settles it |
|---|---|---|
| Fog | β vectors are a port, never compared with a built map; the blended path needs two unread portal helpers | A kit-built map or a capture (1-h3 D.9.2, D.9.4) |
| Camera FX | Lightshafts gate on bit 0; SSAO script use; 15/16 LUT scale unverified; screen-effect defaults; which exposure a still view takes | In-game capture (1-h3 C.7) |
| Structure | Lightmap sampler filter value 7; how `z_far` is chosen; Halo 3's fade dither against ODST's `dither_pattern2` | `submit_extern_texture`, `render_camera_build`, the pattern shader (1-h3 §13.6–.7; 1-odst §7.9) |
| Decorators | No baked output to compare; bounce lobe R/G assumed; who bakes shipped maps | A cache-built map (2-h3 §14.15) |
| Decals | MCC depth-bias values; `render_pass = transparent` | `set_z_buffer_mode` mode 6 (2-h3 §14.5) |
| Water | Is the depth-only pass live; MCC's depth clear; `time_warp` function blobs | `render_method_submit`'s failure path (1-h3 B.7) |
| Objects | Rotation formula unchecked on a pitched placement; shadow apply blend inferred; airprobe blend per BSP or global | A kit comparison; G `0x18022B8D4` (2-h3 §14.9, .11, .12) |
| Flares | MCC `lens_flare_evaluate_parameters`, expected pixel count | Decompile `sub_180297CE8` (1-h3 E.8) |
| ODST | Placement flag bits 10 and 12 unnamed; reader of light flag `only affects objects` | 2-odst §14.2–.3 |

## 9. Suggested build order

1. Scene model: drawables with transforms and per-draw constants, free camera, reversed-Z depth (all games).
2. Typed scenario reader, resource merge, zone sets (H3, ODST, Reach; H2 alike).
3. Structure decode: Lbsp-or-sbsp choice; buffers keeping cluster, instance, part-flag and sort data; instancing (gen3).
4. `world` and `rigid` vertex types; structure under default lighting from the sky probe (gen3).
5. Lightmaps: BC3 arrays, `static_per_pixel`, per-vertex, probe and PRT paths (H3, ODST).
6. Sky objects, sun (H3, ODST, Reach).
7. Camera FX: cfxs postprocess, exposure, bloom, composite (H3, ODST).
8. Atmosphere: cluster palettes, skya postprocess, per-method overrides (H3, ODST).
9. BSP queries and collision rays; placements with BSP membership, variants, poses, devices at rest.
10. CPU lightmap sampler → object lighting, then shadows.
11. Cubemap lists; simple and expensive lights; flares.
12. Water.
13. Decals.
14. Decorators: corrected packing, bake, light through step 10.
15. Structure transparents, patchy fog, effect scenery, weather, flocks.
16. ODST deltas: `stipple`, externs by name, 15 types, camera-FX overlay, VISR on a level.

## 10. Contradictions between reports

| # | Subject | Sides |
|---|---|---|
| 1 | Cluster per-vertex branch; two-set lightmap choice | 1-odst §1: ODST-only. 1-h3 §2.1, §2.3: both read in `halo3.dll` |
| 2 | Where object probes live | 2-odst §3.1: Halo 3 reads the sLdT root. 2-h3 §2.1: Halo 3 MCC reads each Lbsp. 1-h3 §3.8 lists the sLdT blocks |
| 3 | Object fade clamp [0.001, 3]; throttle bit 3; decorator resolution scale | 2-odst §1 rows 8–10: ODST-only. 2-h3 §11, §3, §5.4: the same in Halo 3 MCC |
| 4 | Environment objects | §8 item 3 |
| 5 | Decorator instance bytes and light | 2-h3 §5.2–5.3: clamp 65534, quaternion + 127, lit RGBE colour, cluster by leaf test. 2-odst §6: clamp 65,535, signed bytes, tint × 255 + ground tint, groups from stored placement indices, "baked light = tint" |
| 6 | Decal origin | 2-h3 §6.1: + 0.1 × up. 2-odst §7: bake not found; place the scenario element as stored |
| 7 | What sets stencil 32 against decals | 2-h3 §6.3: decorators. 1-odst §4.9: "objects" (both may hold) |
| 8 | Fade stencil bits | 1-odst §4.2: bits 0–5. 2-h3 §11: read mask 31 |
| 9 | sbsp per-instance lightmap UVs | 01 B4: `020_bsp_000`'s sbsp "also carries" the block, values matched on one mesh (wording ambiguous). 1-h3 A.9.1: its `texture coordinates` hold 0 elements in guardian, jungle 000, 050 |
| 10 | Water translation | 1-h3 B.5, 00 §11: the translator trips / has no stage. README: water's three entries translate in the harness |
| 11 | `static_per_pixel` | 00 §4: never compiled. README: translates in the harness. 03 §3.3.7: 15 such passes fail pipeline creation |
| 12 | h100 decorators | 02 §2: 41,337. 2-odst §2.1: that counter is stale; set 0 alone holds 95,819 |
| 13 | Superseded inside Halo 3 | 1-h3 §11 row 10 and E.1.6 (inferred) are replaced by 2-h3 §4 and §6.2 |
