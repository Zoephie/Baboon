# 4 — Halo: Reach (MCC): digest for the scenario-preview plan

Folded from `1-reach-level.md` (**1-reach**), `2-reach-placed.md` (**2-reach**),
`3-reach-carryover.md` (**3-reach**, which wins where it differs), `00`–`03`
and the README log.

Marks, as the reports use them: **[XM]** read in the Xbox 360 debug build and in
MCC, agreeing; **[X]** Xbox 360 build only; **[M]** MCC only; **[tag]** kit tags;
**[hlsl]** kit shader source; **[faux]** decompiled MCC tool source; **[data]**
computed over kit tag data; **[inf]** inferred. Stage numbers are §2's.

## 1. What a level is made of

"Ready" = loose kit tags hold it usable; "Rebuild" = load-time work (§5).

### 1a. Structure and its light

| Element | Source (tag: block / field) | Loose tags | How it draws | Ref |
| --- | --- | --- | --- | --- |
| Cluster meshes | Lbsp `imported geometry` when the lightmap is valid (import checksums and mesh counts equal, lighting data present), else sbsp `render geometry`; sbsp `clusters[].mesh index`; vertex type `world` | Rebuild: no tag holds a vertex or index buffer; stored part flags are not authoritative | Visible-cluster order, part order, no shader sort. Always two-pass in MCC | 1-reach §2.1–2.2, §11; 3-reach §4.1, §4.3 [XM] |
| Instanced geometry | sbsp `instanced geometry instances[]` → definition `mesh index`, `compression index`; Lbsp `instances[]`; vertex type `rigid`, `Nodes[0]` = the instance's 4×3 matrix | Rebuild buffers | Before its cluster's mesh, stippled by its fade byte. Single-pass beyond 12 wu + its sphere radius when no decal is on it, else two-pass | 1-reach §2.6, §2.8; 3-reach §4.1–4.2 [XM] |
| Instance imposters | sbsp `instance imposters` → `instance_imposter_definition` `instances[]`; instance `imposter transition complete distance` | Distances ready; buffers rebuilt | Stage 4, explicit 117 `render_instance_imposter`, vertex type 26, entry 0 polygon / 1 atlas card | 1-reach §2.8; 2-reach §10; 3-reach §4.8 [XM fade] |
| Lightmap, per pixel | scenario `new lightmaps` → sLdT `lightmap BSP references[bsp]/lightmap bsp data reference` → Lbsp `light direction texture reference` (2D `dxn_mono_alpha`), `light intensity texture reference` (3-layer `dxt5` array), `perpixel compression scalar`. UVs: Lbsp raw-vertex `lightmap texcoord`; instances `imported geometry/per_instance_lightmap_texcoords[i]/texture coordinates[]` | Ready. Verified on data: little-endian (ignore `xbox360 byte order`), UV as stored. Instance UVs unverified | Bound per BSP change; entry `static_per_pixel`; dual-vMF decode | 1-reach §3.1–3.3; 3-reach §6 [XM, hlsl, data] |
| Lightmap, per vertex | Lbsp `clusters[c]/pervertex block index`, `pervertex block offset`; `instances[i]/pervertex block index`; `bsp per-vertex data[]/converted lightprobe[]`, `vertex buffer hdr scale`; part flag `per vertex lightmap part` | Rebuild: 6 bytes a probe, packed tight; probe j = raw vertex j | `static_per_vertex`; a raw buffer read by `SV_VertexID − offset`; `g_direction_lut` = `rasterizer\direction_lut_1002` (direction = words 3, 2, 1) | 1-reach §3.4; 3-reach §4.4, §6.3 [XM, hlsl, faux, data] |
| Lightmap, probe instance | Lbsp `instances[i]/probe block index` → `probes[]/vmf terms[16]`, `analytical light index` | Ready | `static_sh`, four lighting constants | 1-reach §2.5, §3.5 [XM] |
| No lightmap | Sky render_model `default dual vmf`, `sun`; `structure bsps[bsp]/default sky`; mesh `lighting policy` | Policy is 0 on every mesh: compute | Policy 1 `static_sh`, 0 `vertex color lighting`, 2 `static_prt_ambient`. `shader_foliage` parts are never lightmapped; a foliage cluster part draws in no opaque pass | 1-reach §2.4, §3.7; 3-reach §4.1 [XM] |
| Transparent parts | Part flag `transparent` (derived: blend mode ≠ 0); render geometry `part sorting position[transparent sorting index]` | Ready | Queued in albedo with the render method's sort layer; stage 13 as pass 2 (`static_*`, blended), per-vertex fog | 1-reach §2.7; 3-reach §4.1 [XM queue; X draw] |
| Sun, baked visibility, cloud gel | Sky render_model `sun`; mask = direction-bitmap second block, or the 2-bit per-vertex mask; `skies[]/cloud texture`, `cloud scale`, `cloud speed`, `cloud direction` | Ready | Analytical-light constants per draw; gel projected along the sun; **no shadow cascade** | 1-reach §3.6; 3-reach §6.2 [XM, hlsl, data] |
| Uber lights | stli `generic light instances`, `bungie light type` 1; named by `analytical light index` on Lbsp `instances`, `probes`, and subparts (`subparts has uberlights info`) | Run the stli postprocess | The analytical light of whatever was baked with it; one draw per subpart | 1-reach §3.6; 3-reach §3, §4.1 |
| Cubemaps | scenario `cubemaps[]`; `structure bsps[bsp]/cubemap bitmap group reference` (32² cubes, a8r8g8b8, 5 mips); image = the bitmap whose `registration point` equals a lookup3 checksum of position × 10 | Rebuild: sbsp `cluster cubemaps`, instance `cubemap sample 0` empty; checksum verified on data | Cluster part: its first listed cubemap. Instance: nearest reference point. Object: its own sample | 3-reach §1; 2-reach §4.2 [XM, data] |

### 1b. Sky, atmosphere, water

| Element | Source | Loose tags | How it draws | Ref |
| --- | --- | --- | --- | --- |
| Sky object | scenario `skies[]`: `sky` (a scenery), `active on bsps`; zone-set PVS `attached sky indices`, `visible sky indices`; model flag `If sky attaches to camera`, `Sky parallax percent` | Ready; `active on bsps` is rebuilt (§3) | Object renderer in four modes (single-pass, albedo, static, attachments + transparents) with ordinary object shaders. At the world origin, depth-tested, world scale; follows the camera only with the flag (2 of 40 sky models) | 1-reach §4; 3-reach §7 [XM] |
| Atmosphere fog | scenario `atmosphere[]/atmosphere` → `atmosphere_fog`; `atmosphere globals`; `atmosphere dumplings[]`; sbsp `clusters[].atmosphere index` | Rebuild: index is −1; copy scenario `scenario cluster data[bsp]/atmospheric properties[i]/type`; run the tag postprocess | One blended setting per view; on unless a script turns it off. Opaque: stage 12, explicit 128 `screen_atm_fog` (a 256² table, then a grid over depth). Transparents: the table sampled per vertex | 1-reach §5, §2.9; 3-reach §4.7, §5.2 [XM] |
| Patchy, planar fog | `atmosphere_fog` patchy fields + `atmosphere_globals` `Fog Bitmap`; `structure_design` `planar fog set/planar fogs[]` | Ready | Patchy: one transparent element, explicit 56. Planar: stage 12, explicit 142 | 1-reach §5.4 [X names] |
| Water | Part with `is water surface` (`world` mesh, `shader_water`); `per mesh temporary[]/raw water data[]`; mesh `water indices start` | Rebuild three streams | Stage 11, MCC: no tessellation draw. One shading pass; each water triangle is an instanced 225-triangle patch, vertex type 18; entry by the cluster's lighting and whether a scene copy exists | 3-reach §4.5 [M] |
| Rain | scenario `weather palette` → `rain_definition`; `clusters[].weather index` | Index copy | Occlusion map (stage 7), particles (stage 14); not traced | 1-reach §9; 2-reach §8 |

### 1c. What stands in it

| Element | Source | Loose tags | How it draws | Ref |
| --- | --- | --- | --- | --- |
| Placed objects | The 13 scenario placement blocks (sound scenery has no geometry; no creature or giant is placed), from the `scenario_*_resource` tags | Ready after the merge and the attachment rebuild | Object renderer; two-pass unless a part has `cannot render two pass`; no distance rule; entry by mesh `lighting policy` [inf] | 2-reach §1, §2.7; 3-reach §4.2 [M] |
| Devices at rest | `device data/position group` → `device groups[]/initial value`; flags `initially open (1.0)`, `initially off (0.0)` | Ready | Position animation at that value [inf] | 2-reach §11 [X] |
| Object light | Stored: Lbsp `scenery probes[]` (by `object id`), `device machine probes[]/probes[0]`, `airprobes[]`; placement `light airprobe name` (`all` = blend the nearest). Else rays into the structure lightmap; else the 6 nearest airprobes; else sky `default dual vmf` + `sun` | Stored ready; sampler to port | Four lighting constants (`terms[3]` = 1, `terms[11]` = t), analytical light, bounce light per object | 2-reach §2 [XM chain, constants; X sampler]; 3-reach §8 |
| Object shadow mask; SSAO | model `lightmap shadow mode`, `shadow fade distance`, bias fields; scenario `global ssao` → `ssao_definition` | Ready | Stage 7: a map per casting root object into the screen mask, then explicit 154 `hdao`; explicit 144 applies the mask to single-pass output | 2-reach §3; 1-reach §1.2, §7 [X] |
| Decals | scenario `decals[]` (`decal palette index`, `manual bsp flags`, `rotation`, `position`, `scale x`, `scale y`) → `decal_system` | Rebuild: sbsp `runtime decals` empty | Into albedo and normal after structure albedo; again after static lighting | 2-reach §6 [X; projector unread] |
| Decorators | scenario `decorators[0]/sets[]/placements[]` → `decorator_set` | Rebuild: cull blocks, 16-byte instances, baked light; stored BSP and cluster indices stale | Stage 4, per block LOD and stipple, sky-0 sun and cloud gel, wind; stencil 9 stamps 0xA0 | 2-reach §5 [M build; X light, draw]; 3-reach §5.2 |
| Scenario lights | stli `generic light instances[]`: a light when `bungie light type` ≠ 0, or `rain volume`, or `has lens flare`. Type 2 `inlined light`, 3 `screen space light`, 4 `rerender lights`; 0 and 1 light nothing. sbsp marker lights (none censused); scenario `light volumes` (0 in kit levels) | Run the stli postprocess | 2: constants in lit shaders. 3: screen pass. 4: redraw with `dynamic_light*`. Markers: cheap screen-space list | 2-reach §7; 3-reach §3 [XM create; X dispatch] |
| Lens flares | Sky `lens_flare` attachment at marker `sun_flare`; every created stli light with a `lens flare reference`, bake-only type 0 included; `light` tags | Ready | Stage 16; occlusion results are summed pixels | 1-reach §4; 3-reach §3, §4.8 |
| Effect scenery; flocks | Placement → the tag's attachments; scenario `flocks[]` (`bsp`, flag `not initially created`) | Ready | As object attachments; boids are produced over time, so no static frame | 2-reach §8 |
| Camera effects | scenario `camera fx palette[clusters[].camera fx index]/cluster camera_fx tag` → scenario `camera effects` → globals default | Index copy | Exposure in stops → `g_exposure`; MCC measures luma carried in the bloom buffer's alpha. Composite = scene × exposure + bloom × 8, gamma, 4×3 `color_matrix`. **No tone curve, no grading LUT** | 1-reach §7; 3-reach §4.6 [XM; hlsl] |

## 2. The frame

Every row: 1-reach §1.2 [XM] for the stage, 00 §3.2–3.3 for "today" (Baboon's
Reach object path).

| # | Stage | Targets | Today |
| --- | --- | --- | --- |
| 0 | Setup: atmosphere, exposure, light list | — | Extend |
| 1 | Clear | depth, albedo, normal | Has |
| 2 | Z prepass (`shadow_generate`, opaque) | depth | New |
| 4 | Single-pass lighting: decorators, imposters, objects, sky 0, far instances | depth, accum_LDR, normal | New stage; decorators draw in the static loop today |
| 5 | Albedo: structure, objects, sky 1, occlusion boxes, decals | depth, albedo, normal | Has objects, model decals |
| 7 | Shadow mask: object shadows, SSAO, rain occlusion | shadow_mask | Has one map over the bounds sphere |
| 8 | Mask onto single-pass output | accum_LDR | New |
| 9 | Static lighting: objects, structure, sky 2, decals | accum_LDR; depth tested, not written | Has objects |
| 10 | Dynamic lights: screen-space, cheap, rerender | accum_LDR | Has all but rerender |
| 11 | Water | accum_LDR, scene copy in `accum_resolve_camo` | New |
| 12 | Fog table, screen fog, planar fog | 256² table, accum_LDR | New |
| 13 | Transparents: sky 3, sorted list with structure parts, patchy fog | accum_LDR | Has sorted blended batches |
| 14 | Cheap particles, rain | accum_LDR | Has cheap particles |
| 15 | Distortion | distortion (½) | Has |
| 16 | Lens flares | accum_LDR | Has |
| 17 | Bloom, exposure measure, composite | bloom chain, display | Has bloom, composite; extend with the camera-fx chain |

Stage 4 before 5 is real. Stages 3 (camera-space cubemaps) and 6 (occlusion
sync) carry nothing more in the reports. Formats and states are in §6.

## 3. Loading rules

| Rule | Detail | Ref |
| --- | --- | --- |
| Resource tags win | Every non-editor load purges each of 21 types' inline blocks whose resource tag loaded and copies the resource in; a missing tag keeps the inline blocks. Crates are in the scenery resource; machines, terminals, controls, device groups in devices. Kit: scenery differs in 4 of 42 pairs | 2-reach §1.1 [XM, tool]; 02 §3 |
| Geometry | Per BSP: Lbsp copy if valid, else sbsp under the sky default. Kit: 9 Lbsp references missing, 24 Lbsps without bitmaps, wetness tags absent | 1-reach §2.1, §10; 02 §2, §6 |
| Zone sets | Active BSPs = `zone sets[z]/bsp zone flags`; skies via `zone sets[z]/pvs index`. m50 has a set with all 13 BSPs | 1-reach §10; 02 §6 |
| sbsp `environment objects` | Never created: each is already a scenario placement (`object id/source` = `structure`, same `unique id`). For exactness re-apply `lock transform to env. object`, `lock type to env. object`, `lock name to env. object` | 2-reach §1.2 [X; M located] |
| BSP attachment | `can attach to bsp flags` is rebuilt at each BSP activation, before creation; the stored value (0 on most mobile placements) only accumulates. `manual bsp placement` → `manual bsp flags`; otherwise stored OR sphere mask (non-mobile `default` types also OR `1 << origin bsp index`); a child takes its ultimate parent's flags. Sphere mask: the bounding-sphere centre has a leaf in that BSP, or the sphere hits its collision BSP. Skies first: `active on bsps` from the clusters' attached sky, else sky 0 | 3-reach §2 [XM]; 2-reach §1.5 |
| Creation | Types in enum order. Needs flags & loaded BSPs. Skipped: `not automatically`, `never placed`, null palette entry, a name already created. `pvs bound` and `startup` have their own passes (neither occurs in m35 or 20_sword_slayer). No difficulty test; designer zones unread | 2-reach §1.3–1.4, §12 [XM] |
| Datum | A parent's position replaces the child's; scale ≤ 0 is 1 | 2-reach §1.6 [XM] |
| Multiplayer | A shipped map's default variant equals the scenario placements, filtered by `game engine flags` and `game engine symmetric placement`. `spawn flags` `hide unless megalo required` marks mode props (159 of 389 on 20_sword_slayer): hide unless a mode is picked | 2-reach §1.7, §12 [X; M in part] |
| Forge | `forge_halo` holds 19 scenery, 30 effect scenery; `map variant palettes` are the Forge menu. Forge maps are `.mvar` variants: none in the kit, format unread | 2-reach §1.7 |
| Not shown at load | AI (no m35 squad has `initially placed`), flocks with `not initially created`, script-created objects | 2-reach §9 [X] |

## 4. Shader generation work list

Reach BSP families: shader, terrain, custom, halogram, water, foliage, glass,
decal, mux (02 §3). Today only the skinned vertex type compiles outside tests
(00 §4). Entry indices are the rmdf's (1-reach §2.4).

| Entry or shader | Vertex types | Status | Fed with |
| --- | --- | --- | --- |
| `albedo` 1 | world, rigid | Extend | Instance matrix, compression (1-reach §2.6) |
| `static_per_pixel` 3 | world, rigid | Extend: translates on skinned (README); the app never compiles it | Lightmap UV `TEXCOORD1` (instances bind their own buffer); per BSP two textures and `p_lightmap_compress_constant_0.x`; `rasterizer\diffusetable`; analytical light per draw; shadow mask (1-reach §3.2–3.6; 3-reach §4.4) |
| `static_per_vertex` 4 | world, rigid | Extend | Raw probe buffer; `per_vertex_lighting_offset` per cluster or instance; direction LUT (3-reach §4.4) |
| `static_sh` 5 | world, rigid | Extend | Four constants from `probes[]` or the sky (1-reach §3.5, §3.7) |
| `vertex color lighting` 14 | all | New | Vertex colour `TEXCOORD2`, float3; never beside a lightmap UV (3-reach §4.4) |
| `single_pass_per_pixel` 18, `_per_vertex` 19, `_single_probe` 20, `_single_probe_ambient` 21 | rigid, skinned | 20 exists. MCC uses them for far instances and for parts flagged `cannot render two pass` (foliage); never for clusters. One path may serve [inf] | As the static twins (3-reach §4.2) |
| `shadow_generate` 10 | world, rigid | Extend | (1-reach §2.2) |
| `dynamic_light` 9, cinematic 17; MCC `dynamic_light_hq_shadows` 24, `dynamic_light_cinematic_hq_shadows` 25 | all | 9 compiles, undrawn; 24/25 new | Per light; shadow map unread (1-reach §1.3; 2-reach §7) |
| Water, four "flat" bodies: 18 `single_pass_per_pixel`, 19 `single_pass_per_vertex` (scene copy, opaque); 2 `static_default`, 1 `albedo` (no copy, blended) | type 18 `water`: per-instance triangle records, barycentric patch vertices | New. The corpus has water's `static_per_pixel` (never selected in MCC), `static_per_vertex`, `shadow_generate` only | Scene copy and its size; lightmap pair or probe buffer; cluster cubemap (3-reach §4.5) |
| Underwater fog: explicit 58 `water_ripple`, entry 11 | type 19 | New, camera under water only | (3-reach §4.5) |
| Explicit 117 instance imposter | type 26 | New | Atlas, fade (1-reach §2.8) |
| Explicit 128 `screen_atm_fog`: `albedo`, `default`, `static_sh` | screen | New | Seven vectors + four LUT vectors per frame, depth (1-reach §5.3–5.4) |
| Fog in transparent entries | — | Extend: zeroed today | LUT constants, table as vertex texture (1-reach §5.3) |
| Explicit 142 planar fog, 56 patchy fog, 144 `shadow_single_pass_apply`, 154 `hdao`, 98 `ssao_downsample_depth` | — | New | (1-reach §12) |
| Exposure measure: explicit 29, 159, 49, 51, 35 | screen | Not in 00 | Weights bitmap `auto_exposure_weight` (3-reach §4.6) |
| Decorators | instance type 20 | Extend | Block bounds; RGBE light and sun byte per instance; sky-0 sun, cloud gel (2-reach §5) |
| Decal `default` | world decal vertices | Extend from model decals | Built buffers (2-reach §6) |
| Sky | — | Exists: object shaders | Sky probe, sun (1-reach §4) |

MCC differences [M]: entries 24/25 when `high_quality_shadows` and
`high_quality_shadow_filter` are set (both default on); the per-vertex lightmap
is a raw buffer at vertex-shader slot 17, not a stream (1-reach §1.3). The
single-pass-only mode is constant false; water is never tessellated
(3-reach §4.2, §4.5).

## 5. Builders to port

| Builder | In → out | Size | Ref |
| --- | --- | --- | --- |
| Vertex and index buffers | Raw vertices → slot 0 standard, 1 lightmap UV (Lbsp only), 2 vertex colour, 3 PRT. The engine's `extract_render_geometry_meshes_at` applies `compression info[0]` to every mesh | M | 1-reach §11; 3-reach §4.4; 01 §A2 |
| Part flags; mesh `lighting policy` | sbsp `materials` → `specialized render`, `transparent`, `cannot render two pass` (group `rmfl`), `cannot render single pass render` (no compiled pixel shader for entry 20 or 21). Policy: vertex colour → 0, PRT ambient → 2, else 1 | S | 3-reach §4.3 [M head; faux]; 1-reach §11 |
| Lightmap UV streams | Lbsp `lightmap texcoord`; `per_instance_lightmap_texcoords[]` (engine helper exists, uncalled) | S | 1-reach §11; 01 §A3 |
| Per-vertex lightprobe pack | `converted lightprobe` → 6 bytes, `ceil(1.5 · N)` dwords | S | 1-reach §3.4; 3-reach §4.4 [faux] |
| Cluster indices | scenario `scenario cluster data[bsp]` → atmosphere, camera fx, weather | S | 1-reach §2.9 [X] |
| Atmosphere postprocess, constants | Raw `atmosphere_fog` → seven vectors, LUT constants; dumpling weights | S | 1-reach §5.2–5.3; 3-reach §4.7 [XM] |
| stli postprocess | `has lens flare`, `rain volume`, fade distances; definitions: intensity × 125.78616 · s, bounds × 0.01, hotspot units | S | 3-reach §3 [M, faux] |
| Water streams | Per water triangle: three raw vertices (14 floats each), three `base texcoord` from `raw water vertices`; a shared barycentric patch (layout unread) | M | 3-reach §4.5 [M, faux] |
| Cubemap lists, instance samples | Checksum → image; points → leaf → cluster; nearest-point fallback for empty clusters | M | 3-reach §1 |
| Decorator blocks, instances | Placements → leaf → per-cluster grid → 16-byte records | M | 2-reach §5.1 [M] |
| Decorator baked light | 10 rays into the lightmap → RGBE, sun byte | L | 2-reach §5.2 [X] |
| Runtime decals | Bin by cluster, project onto collision, clip | L | 2-reach §6 [X] |
| BSP attachment, sky `active on bsps` | §3's rule; needs leaf-at-point and sphere against collision BSP | M | 3-reach §2 |
| Resource merge; structure-object locks | 21 types | M | 2-reach §1.1–1.2 |
| Lights from stli | Instances → inline, screen-space, rerender lists; flares | M | 2-reach §7; 3-reach §3 |
| Object lighting sampler | Probe match, airprobe blend, lightmap ray sample, `construct_analytical_light_from_dualvmf` | L | 2-reach §2 |

## 6. Renderer requirements

| Need | Figure | Ref |
| --- | --- | --- |
| Counts | m50: 7.44 M triangles drawn from 1.40 M unique; 29,482 instances of 3,497 definitions; 46,532 parts; 719 shaders, 1,114 bitmaps. Decorators: 136,310 on m35, 248,264 on m10 | 02 §2, §3, §5; 2-reach §12 |
| Memory | m50's sbsp + lightmap tags are 901 MB; a parsed tag peaks at 7–14× its size: decode and drop | 02 §5; 01 §A8 |
| Textures | `dxn_mono_alpha` 2D and 3-layer `dxt5` arrays to 1792², no mips; 32² cubes; a 92×1 `signedr16g16b16a16` LUT. Today all decode is 8-bit RGBA and no array uploads | 1-reach §3.2; 3-reach §6.3; 00 §5.2 |
| Targets | accum_LDR **R11G11B10F** (no alpha; nothing reads one); scene copy RGBA16F; albedo RGBA8; normal R10G10B10A2; shadow maps D24S8 800² to 128², MCC 1600²; fog table and bloom chain RGBA16F | 3-reach §5.1; 1-reach §1.1 [M] |
| Depth | D32F + S8, **reversed z**: compare ≥, biases negated; clear value unread | 3-reach §5.1–5.2 [M] |
| States | Z, blend (18 modes), cull, colour-write and stencil numbers are decoded into tables | 3-reach §5.2, app. A [XM] |
| Stipple | Cross-fades use a fade byte; stencil 9 stamps 0xA0, 26 has no effect | 1-reach §2.8; 3-reach §5.2 |
| Per-draw constants | BSP: lightmap pair, scalar, cubemap group. Cluster: per-vertex offset, cubemap. Instance: matrix, compression, lighting kind, analytical light, cubemap, stipple. Object: §1c | 1-reach §2.5; 2-reach §2.6; 3-reach §4.1 |
| Instanced draws | Water: 675 indices × (index count / 3) instances, per-instance vertex streams | 3-reach §4.5 |
| Flags by name | Part flags are derived at BSP connect. Model flags must be resolved by option name: bit positions differ between tags | 3-reach §4.3, §7 |
| Transparent sort | Render-method sort layer, then the part's plane or point (instance-transformed); comparator not in the reports | 1-reach §2.7; 3-reach §4.1 |
| wgpu | The raw probe buffer becomes a storage buffer or 2D uint texture; occlusion queries are boolean where the game sums pixels; 16 samplers a stage on Metal (one Reach stage declares 17 textures); 1,151 pipelines took 149 s cold. No tessellation stage is needed | 03 §0, §3.3; 3-reach §4.4–4.5, §4.8 |

## 7. Corrections to what Baboon does today

| Today (00) | The game | Ref |
| --- | --- | --- |
| Reads sbsp `render geometry` | Draws the Lbsp copy; the sbsp's has zero lightmap UVs | 1-reach §2.1 |
| Copies and bakes every instance | One mesh per definition, matrix per instance | 1-reach §2.6 |
| BSP materials on the skinned object path, one probe | `world` / `rigid`, entry by lightmap record | 1-reach §2.4–2.5 |
| Lit entry = first of `static_sh`, `static_per_vertex`, `default`, `albedo` | By mesh `lighting policy` ([inf] for objects) | 1-reach §2.4; 2-reach §2.7 |
| Blended → `single_pass_single_probe` | Transparent structure parts draw `static_*` as pass 2 | 1-reach §2.7 |
| A BSP material is one batch, no sort point | Each part sorts by its plane | 3-reach §4.1 |
| Parts dropped by part type | Passes filter on part flags derived from the materials | 3-reach §4.3 |
| Decorators in the static loop, one light, white sun straight up, default wind | Stage 4; baked light per placement; sky-0 sun; the camera BSP's wind | 2-reach §5, §8 |
| Atmosphere switched off | Screen pass; per vertex on transparents | 1-reach §5.4 |
| One default cube | Per cluster, instance, object | 3-reach §1.3 |
| One shadow map over the bounds | Per casting root object, into a screen mask | 2-reach §3 |
| Albedo, normal RGBA16F; depth 24 | RGBA8, R10G10B10A2, reversed D32F | 3-reach §5.1 |

No change needed: `extract-bitmap` decodes the lightmap pair correctly
(3-reach §6.1).

Contradictions, later wins:

- `can attach to bsp flags`: 2-reach §1.5 finds the stored value 0 on most mobile placements and infers a rebuild (its §13.17); 3-reach §2 read it in both builds. §3 above is round 3's rule.
- Cubemap builder: absent per 1-reach §11, found in 2-reach §4.1, exact in 3-reach §1.
- `cannot render two pass` forces single-pass for instance parts only (3-reach §4.1 over 1-reach §2.3).
- Water: 1-reach §8 is the Xbox 360's; MCC is 3-reach §4.5.
- Auto exposure reads the bloom buffer's alpha, not scene alpha (3-reach §4.6 over 1-reach §13.1).
- An stli light carries its `user control` tag; bake-only lights with a flare show it (3-reach §3 over 2-reach §7).
- 2-reach §2.3's model flag bits are the engine's, not the files' (3-reach §7).

## 8. Open questions and risks

Closed by round 3 (3-reach §8): cubemap checksum, BSP attachment rebuild,
lightmap decode, accumulation format, mode numbers, sky factor, and the MCC
re-reads of the structure, water, camera-fx and atmosphere bodies.

**Must settle before building**, most plan-changing first:

1. One lighting path or two. MCC draws instances beyond 12 wu single-pass, so `single_pass_*` across families is real work unless the inferred "same inputs" holds. Settle by reading both entries' bodies or comparing shots (1-reach §2.3; 3-reach §4.2).
2. The per-vertex probe fetch under wgpu: whether `SV_VertexID` and `gl_VertexIndex` agree with a base vertex is not in the reports. The wgpu proof round.
3. Memory and cold pipeline cost of a 13-BSP level: unmeasured (01 §A8; 03 §3.4).

**Settle when that phase is built:**

- Still Xbox 360 only: decals (`collide`, `build_mesh`), the lightmap ray sampler, light dispatch, shadows, object fades, model LOD (2-reach §13.6–8).
- MCC shadow-generate, dynamic-light and z-prepass iterators; depth clear value (3-reach §9.1–2).
- Water: patch layout, per-part visibility, underwater pass, ripple textures (3-reach §9.3).
- Per-pixel instance lightmap UVs against data; LUT index range beyond one BSP (3-reach §9.4–5).
- `collision_bsp_test_sphere` flags; who fills the single-pass distance table (3-reach §9.6–7).
- Flag remap by name is inferred; the shipping DLL was checked for one item (3-reach §9.9–10).
- Lens flare creation, occlusion, fade (3-reach §9.11).
- Designer zones; megalo visibility; `.mvar`; device pose; flocks; rain (2-reach §13).

## 9. Suggested build order

Sharing notes come from the README log only.

1. Scene of drawables with per-draw transforms and constants, instancing, a free camera, reversed depth, shared texture and pipeline caches. All games.
2. Engine: scenario model with the resource merge and zone sets; sLdT and Lbsp readers; geometry decode by vertex type with derived part flags. Halo 3, ODST and Halo 4 also draw the lightmap tag's geometry.
3. Buffers; structure through `albedo` on `world` and `rigid`.
4. Lightmap entries, sun and baked mask. Same shape as Halo 3 and Halo 4, other decode.
5. Sky object. Halo 3's sky is also a scenery object.
6. The frame of §2: targets, sorted transparents, camera-fx chain, composite.
7. Atmosphere. Halo 4 also fogs by screen pass; Halo 3 per vertex.
8. Placements: BSP attachment, creation rules, devices. The resource merge is shared with ODST and Halo 3's tools.
9. Cubemaps; object lighting.
10. Shadow mask; SSAO.
11. stli lights and flares; rerender later.
12. Decorators: blocks, baked light (Halo 3's bake has the same 10-ray, RGBE shape).
13. Decals.
14. Water as flat instanced patches.
15. Imposters and fades; patchy and planar fog; rain; multiplayer filters.
