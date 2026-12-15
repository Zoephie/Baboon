# Halo 3 (MCC) — how the level's world is drawn

Round 1 of the scenario-preview research: everything in a Halo 3 level that is not a placed object,
read from the engine. Placed objects, object lighting and lights are round 2 and are only listed here.

## 0. Sources, conventions, how to read the marks

| Mark | Meaning |
|---|---|
| `[read]` | Read in code. "Ares `file:line`" = `/Users/camden/Source/MonkeyNuts/Ares/source/…` (2014-era MCC decompilation). "MCC `0x18…`" = the current `halo3.dll` (`~/Halo/halo3_mcc/halo3.dll.i64`, stripped; addresses are this database's). "360 `0x82…`" = `halo3_cache_debug.xex` (March 8 2007, Bungie symbols). "HLSL `name.fx`" = the kit's `tags\shaders\<name>_fx.hlsl_include` source text. |
| `[tag]` | Seen in a kit tag under `~/Halo/halo3_mcc/tags` (tag + field named). |
| `[inferred]` | Not read directly; reasoning stated. |

* **MCC wins.** Where the three code sources differ the MCC behaviour is given and the difference is called out
  ("MCC-only", "differs from Ares").
* "tool" = MCC `tool.exe` (`~/Halo/halo3_mcc/tool.exe.i64`), read for the cache-build rules of §11.
* **Parts.** §5, §7, §8, §9 and Appendix A are self-contained parts (D, C, B, E, A) with their own local section
  numbers; "D.3.1" means subsection 3.1 of Part D (§5). Each part states its own evidence marks (they refine
  `[read]` by source) and ends with its own open questions; editor's notes at the top of a part record what was
  settled after it was written. Scratch paths named inside the parts (`r1-h3/…`) were working files and may be gone;
  the HLSL names there are the kit's `tags\shaders\*.hlsl_include` tags.
* Function names found in `halo3.dll` this round were written into the database (45 names, saved; 7 more in `tool.exe.i64`); the ones
  with `_mcc` suffixes are descriptive names for functions Ares does not have in that shape.
* Entry point numbers are the engine's `e_entry_point` (Ares `rasterizer/rasterizer_constants.h:12`), which is also the
  `entry point` enum stored in `render_method_definition` tags `[tag]`:

| # | Engine name | Kit `rmdf` name | HLSL function stem |
|---|---|---|---|
| 0 | `_entry_point_default` | default | `default` |
| 1 | `_entry_point_albedo` | albedo | `albedo` |
| 2 | `_entry_point_static_lighting_default` | static_default | `static_default` |
| 3 | `_entry_point_static_lighting_per_pixel` | static_per_pixel | `static_per_pixel` |
| 4 | `_entry_point_static_lighting_per_vertex` | static_per_vertex | `static_per_vertex` |
| 5 | `_entry_point_static_lighting_sh` | static_sh | `static_sh` |
| 6–8 | `_entry_point_static_lighting_prt_ambient/linear/quadratic` | static_prt_ambient/linear/quadratic | `static_prt_*` |
| 9 | `_entry_point_dynamic_lighting` | dynamic_light | `dynamic_light` |
| 10 | `_entry_point_shadow_generate` | shadow_generate | `shadow_generate` |
| 11 | `_entry_point_shadow_apply` | shadow_apply | `shadow_apply` |
| 12 | `_entry_point_active_camo` | active_camo | `active_camo` |
| 13 | `_entry_point_lightmap_debug_mode` | lightmap_debug_mode | `lightmap_debug_mode` |
| 14 | `_entry_point_vertex_color_lighting` | vertex color lighting | `static_per_vertex_color` |
| 15 | `_entry_point_water_tessellation` | water tessellation | (water) |
| 16 | `_entry_point_water_shading` | — | (water) |
| 17 | `_entry_point_dynamic_lighting_cinematic` | dynamic_light_cinematic | `dynamic_light_cine` |

  The kit's `entry.fx` has its *own* numbering for `#if ENTRY_POINT(...)` tests (12 = `debug_radiance_map`,
  13 = `static_per_vertex_color`, 14 = `lightmap_debug_mode`, 15 = `dynamic_light_cinematic`) `[read]` HLSL `entry.fx`;
  it is a source-side switch only and must not be confused with the engine enum.

### 0.1 Findings that shape the plan

Reading guide: §0.1, §1–§4, §6 and §10–§13 are the spec's spine (about 55 KB). §5 (D), §7 (C), §8 (B), §9 (E) and
Appendix A are reference depth for their topic (40–75 KB each); each opens with its own summary.

1. **Frame order** (MCC, confirmed in `halo3.dll`): albedo (decorators → first-person → objects → structure → sky → decals) →
   SSAO → static lighting (objects → structure → sky → decals) → object shadows → dynamic lights → first person → water →
   transparents (sky transparents first, patchy fog sorted in) → distortion → lens flares → post. §1.
2. **Structure draws with five paths chosen per part**: `static_per_pixel` (lightmap atlas), `static_per_vertex`
   (per-vertex probes), `static_sh` / `static_prt_*` (single probe), `static_sh` with default lighting (no lightmap),
   and plain `albedo` in the prepass. The rule is in §2.3; it reads the *lightmap record's* indices, not the
   instance's policy enum (except for the PRT test).
3. **When a BSP has a valid lightmap the game draws the lightmap tag's copy of the geometry**, not the sbsp's (§2.1).
   In loose tags that copy is the only one with lightmap UVs, and its vertex counts differ from the sbsp's (§3.9).
4. **Lightmap = one BC3 array atlas per BSP**: 8 layers (4 SH coefficients × 2) + 2 layers (dominant light colour),
   decoded by `sample_lightprobe_texture` with five scales from the Lbsp (§3.2). Both bitmaps and all UV / per-vertex
   data are present and decodable in the kit's loose tags (§3.9).
5. **The sky is a scenery object** drawn in world space at scale 1 in three passes; only one sky draws per frame;
   it also supplies the default lighting probe and the sun (§4, §3.6–3.7). There is no sky render method.
6. **Fog is per-vertex analytic scattering inside every lit vertex shader**, seven constants per view blended from
   the `skya` settings around the camera, overridden per render method by two flags; no full-screen fog pass except
   patchy fog and underwater (§5).
7. **Exposure, bloom and the tone curve** are fully specified in §7: `g_exposure.x = 0.66943 × 2^stops`, both accumulation
   targets 8-bit sRGB in MCC (dark = ÷128), composite from LDR + bloom, curve `1.5c − 0.5c³`, then a 15/16 LUT scale.
8. **Water in MCC needs no compute or structured buffer** to shade: an instanced barycentric patch per triangle, or
   plain triangles with the source's non-tessellated vertex path (§8).
9. **Much of what the game reads is cache-build output missing from loose tags** — cluster atmosphere / camera-fx
   indices, `skya` β vectors, `cfxs` compiled values, cluster cubemap lists, runtime decals, decorator runtime data,
   all vertex buffers. The rebuild rules that were read in `tool.exe` are collected in §11.

---

## 1. Frame order for a world view

`c_player_view::render` — Ares `render/views/render_player_view.cpp:1386`; **MCC `0x180285378`** (found from the only
live hs-global in the function, `render_lightmap_shadows` → `0x1808AC58C`, then decompiled and matched call by call);
360 `?render@c_player_view@@UAAXXZ`. The MCC order below is the MCC decompilation; Ares agrees except where noted.
Target numbers are MCC `c_rasterizer::e_surface` values seen as immediates (3 = depth-stencil, 12 = accum LDR,
13 = accum HDR, 18 = albedo, 20 = normal); formats and what each holds are in §7.

### 1.1 Per-view setup (before any draw)

| Step | Function | Where |
|---|---|---|
| Clear extern bindings | `render_method_clear_externs` | Ares :1398 |
| Camera's cluster | `get_starting_cluster(&cluster_reference)` | Ares :1400; MCC `sub_180279938` |
| Atmosphere blend weights | `c_atmosphere_fog_interface::compute_cluster_weights(cluster, eye)` | Ares :1402; MCC `sub_1801C51C4` (§5) |
| Object/light attachments | `c_object_renderer::submit_attachments`, `c_lights_view::submit_attachments` | Ares :1403; MCC `0x180285CE4` |
| Water part list, ripple sim | `c_water_renderer::update_water_part_list()` → `is_water_visible`; if visible and ripples active: `ripple_apply`, `ripple_slope` | Ares :1406–1410; MCC `sub_1802814D4`, `sub_1802818CC`, `sub_180281F78` (§8) |
| HUD turbulence | `chud_draw_turbulence` | Ares :1419 |
| Screen effects → exposure boost | `screen_effect_sample(position, forward, &screen_effects, user)` | Ares :1427; MCC `sub_1801C64E8` |
| Camera FX | `setup_camera_fx_parameters(screen_effects.exposure_boost)` | Ares :1083/:1428; MCC `0x1802847A8` (§7) |
| Cinematic clip planes | `setup_cinematic_clip_planes` | Ares :1315; MCC `0x180284F68` |
| Simple (un-shadowed) dynamic light list | `m_lights_view.clear/build_simple_light_draw_list` | Ares :1430–1433 |
| Atmosphere constants for the view | `populate_atmosphere_parameters(cluster, &weighted)` → `set_default_atmosphere_parameters` → `restore_default_atmosphere_constants` | Ares :1436–1442; MCC `sub_1801C5534`, `sub_1801C55C0` (§5) |
| Stipple, decals | `rasterizer_stipple_initialize`; `c_decal_system::submit_all` | Ares :1444–1445; MCC `sub_1802B717C`, `sub_1801C0DEC` |

### 1.2 Stages

| # | Stage | Function (Ares line → MCC address) | Targets bound | What is drawn, in order |
|---|---|---|---|---|
| 1 | **Albedo** | `c_player_view::render_albedo` :1251 → `0x180284D34` | RT0 = albedo (18), RT1 = normal (20), depth-stencil (3); cleared by `setup_targets_albedo(…, clear=true)` (MCC `0x180278E54`: RT0 = 18, RT1 = 20, RT2/RT3 none, then two clears) | (a) **decorators** `c_structure_renderer::render_decorators` (MCC `0x18027F8B4`), with the simple-light list in vertex constants; (b) first-person albedo; (c) object albedo `c_object_renderer::render_albedo(lit)`; (d) **structure albedo** `c_structure_renderer::render_albedo` (MCC `0x18027F818`; z write, cull cw; entry `albedo`); (e) **sky albedo** `submit_and_render_sky(_render_sky_albedo=0)` (MCC `0x1802B193C`); (f) *MCC-only*: instanced-geometry occlusion queries, colour writes off and no colour targets (MCC `0x1802AB730`, §2.6); (g) decals into the albedo target, z read: object decals then `c_decal_system::render_all(_pass_post_albedo = 0)` (`render_albedo_decals` :1229 → MCC `0x180284C94`; §9) |
| 2 | SSAO | `c_screen_postprocess::render_ssao` :1451 → `sub_18029B650` | see §7 | runs right after albedo, from depth/normal |
| 3 | Distortion submit, conditional occlusion tests | `submit_distortions` :775 → `0x180283CD8`; `submit_occlusion_tests(false, true)` → `0x180285C50` | distortion surface (half window) | distortion effects; lens-flare conditional queries |
| 4 | **Static lighting** | `c_player_view::render_static_lighting` :1142 → `0x180284A08` | `setup_targets_static_lighting(exposure, illum scale, dark target, HDR stops, clear, …)` (MCC `0x180279094`): first **copies albedo (18) into accum LDR (12)** and clears accum HDR (C.1.3), then accum LDR (12) + accum HDR (13), depth read | (a) opaque effects `render_effects(_effect_pass_opaque)`; (b) objects `c_object_renderer::render_static_lighting(lit)`; (c) **structure** `c_structure_renderer::render_static_lighting` (MCC `0x18027FFC4`; z read, cull cw; entry `static_per_pixel`, rewritten per part, §2.3); (d) **sky** `submit_and_render_sky(_render_sky_static_lighting = 1)`; (e) decals `c_decal_system::render_all(_pass_post_static_lighting = 1)` (MCC `sub_1801C1004(1)`) |
| 5 | Lightmap shadows | `render_lightmap_shadows` :1025 → `0x180284638` | `setup_targets_static_lighting_alpha_blend` (MCC `0x1802791C4`); shadow buffer | per shadow-casting **object**: shadow map, then a screen-space volume drawn against depth + normal (Ares `render/render_lightmap_shadows.cpp:690–800`). Gated by `render_lightmap_shadows` (the one global of this function that survives in MCC, `0x1808AC58C`). Structure is a receiver only through the depth/normal buffers. Round 2. |
| 6 | Dynamic lights | `m_lights_view.render(user, window, ldr=12, hdr=13, depth=3)` :1485 | accum LDR/HDR additive; shadow buffer per shadowing light | per light: `shadow_generate` for objects + structure (`c_structure_renderer::render_shadows_generate`, MCC `0x180280054`: entry 10, mask shadow-casting), then structure and objects re-drawn additively with `dynamic_light` (or `dynamic_light_cinematic` while a cinematic runs) (Ares `render/render_lights.cpp:326–428`). Round 2. |
| 7 | First person, opaque | `render_first_person(false)` :561 → `0x1802835D4` | accum LDR/HDR | first-person models (own projection, depth squish) |
| 8 | **Water** | `render_water` :990 → `0x18028443C`, only if `is_water_visible` or underwater | accum LDR copied to post LDR; read-only depth | underwater fog, tessellation, shading (§8) |
| 9 | Patchy fog queued | `queue_patchy_fog` :936 → `0x18028431C`, only if the game-state flag `patchy_fog_enabled` | — | adds one transparent element at the atmosphere's sort distance/layer; drawn inside stage 10 (§5) |
| 10 | **Transparents** | `render_transparents` :726 → `0x180283B84` | `setup_targets_static_lighting_alpha_blend`; externs: depth, scene LDR copy | (a) **sky transparents** `submit_and_render_sky(_render_sky_transparents = 2)`; (b) implicit geometry; (c) transparent effects; (d) `c_transparency_renderer::sort()` + `render()`: transparent **structure parts**, object parts, patchy fog, sorted by layer then distance |
| 11 | Game engine, distortion apply (+ motion blur) | `game_engine_render`; `apply_distortions` :858 → `0x180283F78` | accum LDR → post LDR → accum LDR | full-window displacement |
| 12 | First person, transparent | `render_first_person(true)` | alpha-blend targets | first-person transparents + first-person effects |
| 13 | Lens flares; occlusion submit | `render_lens_flares` :540 → `0x180283438`; `submit_occlusion_tests(true, false)` | alpha-blend targets | §9 |
| 14 | Damage-flash HUD into the scene | `chud_generate_damage_flash_texture` / `chud_draw_screen_LDR` | LDR only | — |
| 15 | Weather occlusion | `render_weather_occlusion` :1057 → `0x1802846D4` | occlusion depth view | top-down depth for weather particles (§5/§9) |
| 16 | **Post-process** | `c_screen_postprocess::postprocess_player_view` :1560 → `sub_18029C058` (skipped when a screenshot forbids it) | → display | bloom, exposure measurement, tone curve, colour, DOF, FXAA … (§7) |
| 17 | UI | `chud_draw_screen`, `game_engine_render_fade_to_black`, `user_interface_render`, watermarks, saved-film HUD, training text, overhead map, `player_effect_render` | display | — |

Differences between the sources `[read]`:

* **March-2007 360 build**: first person is drawn once, *after* transparents and distortions (callee order of
  `?render@c_player_view@@UAAXXZ`: … `render_water`, `render_transparents`, `render_patchy_fog`, `game_engine_render`,
  `render_distortions`, `render_first_person`, `render_lens_flares`). MCC draws opaque first person at stage 7 and
  first-person transparents at stage 12, and queues patchy fog as a sorted transparent.
* **MCC vs Ares**: the instance occlusion-query pass (1f) is not in Ares; the tiling/"z camera" branches of Ares
  (`c_tron_effect::resolve_and_process_z_camera`) are still present in MCC only as the first-person-albedo ordering
  switch (`dword_1846BBADC & 1`). `end_albedo` always succeeds in MCC (`render_albedo` returns 1).
* Stages 4, 5–6 and 7–15 are each behind a debug toggle in Ares (`render_debug_toggle_default_static_lighting`,
  `…_dynamic_lighting`, `…_sfx`); in MCC those globals have no storage (hs-global table address 0) and the
  stages are unconditional.

### 1.3 The view's structure/object submission

`c_player_view::render_submit_visibility` (Ares :448): `c_transparency_renderer::reset/push_marker`,
`c_structure_renderer::reset/push_marker/submit_visibility(true)`, `c_object_renderer::reset/push_marker/submit_visibility`.
The structure part lists built here are reused by every stage above; shadow and light views push their own markers
and submit their own lists.

---

## 2. Structure BSP geometry

All of this is `c_structure_renderer` — Ares `render/render_structure.cpp`; 360 `c_structure_renderer::*`
(`0x82437650…0x8243aae8`); MCC addresses given per function.

### 2.1 Which geometry is drawn: the sbsp's, or the lightmap's copy

`c_structure_renderer::reset_bsp_cached_data(active_bsp_mask)` (Ares :284; MCC `0x18027EE04`) fills two per-BSP
tables used by every draw: `lightmap_bsp_data[bsp]` and `render_geometry[bsp]`.

* `render_geometry[bsp]` = `scenario_structure_bsp_get_render_geometry` (Ares `scenario/scenario_geometry.cpp:77`;
  MCC `0x18024E880`): **the lightmap BSP data's `imported geometry` when the lightmap is valid, otherwise the
  sbsp's own `render geometry`** (sbsp + 752 in MCC). The lightmap's copy is the same meshes with the lightmap
  streams added; mesh/part indices are shared with the sbsp (`cluster.mesh index`, instance definition `mesh index`).
* Validity, MCC (`0x18024E94C`, called with a set number; **differs from Ares**, which has one inline per-BSP block):
  the `scenario_lightmap` tag (scenario field at +1720, Ares `new_lightmaps`) holds two blocks of tag references to
  `scenario_lightmap_bsp_data` tags — `per-pxiel lightmap BSPs` (set 0) and `per-vertex lightmap BSPs` (set 1)
  `[tag]` definitions. The Lbsp for a BSP is the element whose tag has `bsp reference index == bsp index`
  (MCC `0x18024EBC8`). A set is valid when:
  * common: `Lbsp.structure BSP import checksum == sbsp.import info checksum` **and**
    `Lbsp.imported geometry.meshes.count == sbsp.render geometry.meshes.count`;
  * set 0 (per-pixel): both `lightprobe texture reference` and `dominant light intensity texture reference` are set;
  * set 1 (per-vertex): at least one cluster whose mesh has parts exists, and every such cluster has
    `Lbsp.clusters[i].pervertex block index != NONE`.
* Selection, MCC (`0x18024E80C`): state 0 = set 0 valid → use it; else state 1 = set 1 valid → use it; else
  state 2 = no lightmap (`lightmap_bsp_data[bsp] = NULL`, sbsp geometry, default lighting). A global
  (`byte_1846BB778`, no writer found by xref over the whole database) would prefer set 1 even when set 0 is valid.
* Ares/360 rule for comparison (`scenario/scenario_geometry.cpp:46`): one inline `lightmap_bsps` block; valid when
  checksum and mesh count match and both bitmap references are set.

### 2.2 Submission (what becomes a draw)

`c_structure_renderer::submit_visibility(submit_transparents)` — Ares :378; 360 `0x82437e40`; MCC `0x18027EF14`
(same logic; MCC differences noted inline).

**Clusters.** For every visible cluster (visibility list entry carries `mesh_index = cluster.mesh index`): for every
part of that mesh that is renderable (`part.type != lightmap_only`, `part.render_method_index != NONE`, the
material's render method reference is set — `part_is_renderable`, Ares `render/render_mesh.cpp:414`) and passes
the cluster's part bit-vector, one 12-byte record `{flags, cluster_reference, mesh_index, part_index}`. At most 512
cluster-part records and 2048 instance-part records per frame in MCC (`<= 0x1FF`, `<= 0x7FF`); the rest are dropped.

**Instances.** Instanced geometry is reached *through the cluster meshes*: each cluster mesh has `instance buckets`
(`{mesh index, instances[] of instance indices}`), collected in `c_visibility_collection::collect_structure_elements_from_regions`
(Ares `visibility/visibility_collection_structure.cpp:124`). Per instance: bounding-sphere test against the visible
region (`world bounding sphere center/radius`), then a fade alpha (§2.6); an instance is listed once per frame.
`submit_visibility` sorts the visible instance *lists* by mesh index (`instance_list_sort_proc`, Ares :1281), then
for each list, for each part of the list's mesh, for each visible instance: one record
`{flags, bsp, instance index, mesh index, part index, alpha_byte}`. So submission order is mesh → part → instance:
all instances of one part are consecutive (the batching the engine relies on for its state cache; there is no
hardware instancing). MCC then sorts the instance-part order array by a 16-bit key at record + 12
(`sub_18027EEF4`; the key's writer was not found in the submit loop — draw order only).

**Flags per record** (`e_render_structure_mesh_part_flags`, Ares `render/render_structure.h:16`):

| Bit | Name | Set when |
|---|---|---|
| 0 | lit | not transparent and the visibility item is lit (always for camera views) |
| 1 | shadow casting | not transparent and the visibility item casts shadows |
| 2 | transparent | `c_render_method::get_is_transparent(render method)` = **post-process `blend mode != opaque`** (Ares `render_methods/render_method_definitions.inl:70`) |

Transparent parts are additionally handed to `c_transparency_renderer::add_element` with: the part's sorting record
(`part.transparent sorting index` → geometry `part sorting position` = plane, position, radius; for clusters an
index with bit 15 set is used with that bit cleared; for instances position and plane are transformed by the
instance matrix, or the instance origin is used when the part has no record), sort layer = the render method's
`sort layer`, callback `render_transparent_cluster_mesh_part` / `render_transparent_instance_mesh_part`. MCC does not queue a
transparent part of an instance flagged `not for render`.

### 2.3 Draw loop and the entry point rule

`render_cluster_parts(entry_point, mesh_part_mask)` — Ares :1001; MCC `0x180280164`: **all instance parts first**,
then all cluster parts; each is skipped unless `record.flags & mask`.

| Stage | Caller | Entry point passed | Mask |
|---|---|---|---|
| Albedo | `render_albedo` (MCC `0x18027F818`) | 1 `albedo` | lit \| shadow (3) |
| Static lighting | `render_static_lighting` (MCC `0x18027FFC4`) | 3 `static_per_pixel` (13 `lightmap_debug_mode` when the debug mode is on) | 3 |
| Dynamic light | `render_lights` (Ares :904) | 9 `dynamic_light` / 17 `dynamic_light_cinematic` | lit (1) |
| Shadow map | `render_shadows_generate` (MCC `0x180280054`) | 10 `shadow_generate` | shadow (2) |
| Shadow apply | `render_shadows_apply` (Ares :933) | 11 `shadow_apply` | lit (1) — no world render method in the kit defines this entry point (`shader`, `terrain`, `foliage`, `halogram`, `custom`: none; only `skin`) `[tag]`, so `render_method_submit` fails and nothing draws; the live path is the screen-space quad of stage 5 |
| Transparent | callbacks (MCC `0x1802800D8`, `0x1802800E8`) | 3 `static_per_pixel` | transparent (4) |

Only entry point 3 is rewritten per part. **Every other entry point is used as passed.**

**Cluster part** — `render_cluster_mesh_part` (Ares :1038; MCC `0x18028025C` + `select_cluster_entry_point_mcc 0x180280718`):

```
skip if part.flags has "is water surface" (bit 3)                      -- water draws in stage 8
if entry == static_per_pixel:
    if lightmap_bsp_data[bsp] == NULL  or  material.render_method group == 'rmfl' (shader_foliage):
        entry = static_sh;  c_lighting_interface::setup_default_lighting()
    else if Lbsp.clusters[cluster].pervertex block index != NONE                       -- MCC-only branch
         and Lbsp.bsp per-vertex data[that].light probe vertex buffer index != NONE
         and that vertex buffer exists in the render geometry:
        bind it as the lighting stream;  entry = static_per_vertex
    (else stays static_per_pixel)
```

The per-vertex branch for *clusters* is in MCC only (`0x180280718`); Ares :1066 and the 360 build
(`?render_cluster_mesh_part@…`, callees checked) have only the first test. Ares/360 also test
`rasterizer_force_default_lighting()`, which is gone from the MCC function.

**Instance part** — `render_instance_mesh_part` (Ares :1195; MCC `0x1802807EC`) calls
`select_instance_entry_point` (Ares :1091; MCC `0x18028048C`; in the 360 build the same logic is inline). Identical
in Ares and MCC:

```
skip if record.alpha_byte == 0
skip if instance.flags has "not for render" (bit 5)                    -- MCC-only test
if entry != static_per_pixel: use entry as passed
default_lighting = false
if lightmap_bsp_data[bsp] == NULL:
    entry = static_sh; default_lighting = true
else:
    rec = Lbsp.instances[instance index]          -- {lightprobe texture array index, pervertex block index, probe block index}
    if rec.pervertex block index != NONE:
        vb = Lbsp.bsp per-vertex data[rec.pervertex].light probe vertex buffer index
        if vb != NONE:
            if the buffer exists: bind as lighting stream; entry = static_per_vertex
            else:                 entry = static_sh; default_lighting = true
        (vb == NONE: entry stays static_per_pixel with no lighting stream bound)
    else if 0 <= rec.probe block index < Lbsp.probes.count:
        probe = Lbsp.probes[rec.probe]            -- half floats: 9 SH terms x RGB + dominant direction + intensity
        calculate_and_set_ravi_constants(probe SH, 1.0);  set dominant light direction/intensity constants
        entry = static_sh
        if instance."lightmapping policy" == single-probe (2) and mesh has a PRT vertex buffer:
            entry = static_prt_quadratic          -- then narrowed by the mesh's PRT type, see below
    else if 0 <= instance."lightmap texcoord block index" < geometry.per_instance_lightmap_texcoords.count:
        t = geometry.per_instance_lightmap_texcoords[that]
        if t.vertex buffer index != NONE: bind it as the lighting (lightmap UV) stream    -- stays static_per_pixel
        else: entry = static_sh; default_lighting = true
    else:
        entry = static_sh; default_lighting = true
if default_lighting or (material group == 'rmfl' and entry == static_per_pixel):
    c_lighting_interface::setup_default_lighting()
```

Note the last line: a foliage material on a per-pixel instance keeps `static_per_pixel` (foliage's
`static_per_pixel_vs` zeroes green and blue as a warning — HLSL `foliage.fx:319–336`); only *cluster* foliage is
forced to `static_sh`.

The instance's `lightmapping policy` enum (`per-pixel seperate`, `per-vertex`, `single-probe`, `per-pixel shared`
`[tag]`) is read by the renderer **only** in the `single-probe` test above. Which path an instance takes is decided
by which of the lightmap record's indices the lightmapper filled in.

**Final narrowing in `render_mesh_part_default`** (Ares `render/render_mesh.cpp:494`; MCC `0x18028EB94`), for any
mesh:

```
streams: standard = mesh.vertex buffer indices[0]
         lighting = indices[2] (vert color) if set, else indices[1] (lightmap UV) if set   -- before the overrides above
         PRT      = indices[3] if set
if entry == static_prt_quadratic:
    if mesh.flags "mesh has vertex color": entry = vertex color lighting (14)
    else if PRT disabled by the performance throttle (not in a cinematic/terminal): entry = static_sh
    else entry = {No PRT: static_sh, Ambient: static_prt_ambient, Linear: static_prt_linear, Quadratic: static_prt_quadratic}[mesh."PRT vertex type"]
render_method_submit(render method, mesh."vertex type", PRT type, entry)
draw indexed: part.index start/count  (or runs of sub-parts when a breakable-surface bit-vector is present)
```

If the render method's template does not list the entry point (`m_available_entry_points`), the submit fails and
the part is not drawn (Ares `render_methods/render_method_submit.cpp:1838`).

### 2.4 Per-draw state the structure path sets

| What | Rule | Where |
|---|---|---|
| Lightmap context | `render_method_submit_data(valid, bsp, lightmap cluster ref or NONE, lightmap instance index or NONE, cubemap 0 ref+index, cubemap 1 ref+index, blend = 1.0, …)`; when the BSP changes, all per-BSP externs are re-submitted | Ares `render_method_submit.cpp:1364`; MCC `sub_18028ABD8` |
| Cubemap, cluster part | `c_dynamic_cubemap_sample::get_cluster_cubemap_index(cluster)` used for both slots | Ares :1050 (§9) |
| Cubemap, instance part | the instance's `cubemap 0 bitmap index`, cluster reference `{bsp, 0}`, used for both slots (the instance's `cubemap 1` and `cubemap blend factor` are not read here) | Ares :1236; MCC `0x1802807EC` (instance + 112) |
| Instance transform | `render_mesh_submit_rigid_matrix(instance.world_transform)` (scale + forward/left/up + position), re-sent when the instance changes | Ares :1231 |
| Instance decompression | `render_mesh_submit_compression(geometry.compression info[definition.compression index])`, re-sent when the definition changes | Ares :1224 |
| Instance fade | `rasterizer_stipple_set_fade_byte(alpha_byte)`; clusters draw with fade 255 | Ares :1250, :1022 |
| Atmosphere | per render method, for every entry point except `albedo` and `shadow_generate`: flag "custom settings" → `set_atmosphere_constants_by_index(custom setting index)`; flag "no fog" → `disable_atmosphere`; else the view's default constants | Ares `render_method_submit.cpp:1819–1835` (§5) |
| Blend | the render method's post-process blend mode, except dynamic-light entry points (additive) and the motion-blur passes | Ares `render_method_submit.cpp:1905–1919` |
| Cull / depth | albedo: z write, cull cw. Static lighting: z read, cull cw, colour write all | Ares :632–635, :884–886 |

### 2.5 Vertex layouts

MCC D3D11 input layouts (Ares `rasterizer/rasterizer_resource_definitions.cpp:30–75`; cache-build buffers — loose
tags keep float `raw vertices`, Appendix A):

| Stream | Used by | Elements |
|---|---|---|
| 0, `world` | cluster meshes | POSITION float3 @0, TEXCOORD0 float2 @12, NORMAL snorm16×4 @20, TANGENT snorm16×4 @28, BINORMAL snorm16×4 @36 (44 bytes). No compression, no node matrix (`deform_world` is the identity, HLSL `deform.fx:67`) |
| 0, `rigid` | instance meshes | POSITION unorm16×4 @0, TEXCOORD0 unorm16×2 @8, NORMAL/TANGENT/BINORMAL snorm16×4 @12/20/28 (36 bytes); position and texcoord expanded by the definition's compression bounds, then `Nodes[0]` = instance matrix (HLSL `deform.fx:75–110`) |
| 4, lightmap UV | `static_per_pixel`, `lightmap_debug_mode` | TEXCOORD1 unorm16×2 |
| 4, per-vertex lightprobe | `static_per_vertex` | TEXCOORD3…7 = 5 × unorm8×4 (20 bytes) |
| 4, vertex colour | `vertex color lighting` | TEXCOORD3 float3 |
| 2, PRT | `static_prt_*`, `active_camo` | ambient: BLENDWEIGHT1 float; linear: unorm8×4; quadratic: 3 × snorm16×4 |

The lighting stream is chosen by the **entry point**, not by the mesh
(`c_vertex_declaration_table::get_d3d_vertex_declaration_by_entry_point`, same file :296).

### 2.6 Instanced geometry flags, culling, fade

| Field `[tag]` | Effect on drawing `[read]` |
|---|---|
| `flags`: not in lightprobes, does not block aoe damage, collidable, decal spacing | none in the renderer |
| `flags`: render only | breakable-surface state is not looked up for the instance (Ares :1253) |
| `flags`: **not for render** (bit 5; MCC addition, absent from Ares' enum) | the instance is never drawn (MCC `0x1802807EC`) |
| `lightmapping policy` | only `single-probe` is read (§2.3) |
| `lightmap texcoord block index` | selects the per-instance lightmap UV buffer (§2.3) |
| `fade pixels start/end` | fade by projected size, below |
| `cubemap 0 bitmap index` | environment map (§2.4) |

* Culling: bounding sphere against the visible region of the cluster whose mesh lists the instance; an instance is
  added once per frame (mark bits).
* Fade (`c_visibility_collection::compute_instance_alpha`, Ares `visibility/visibility_collection_structure.cpp:450`):
  start/end pixels = the instance's `fade pixels start/end` if `start > 0 && start >= end`, else the scenario BSP
  reference's `default instance fade start/end pixels` if `start > 0 && start > end`, else the globals
  `instance_default_fade_start_pixels/end`. `pixels = projected sphere diameter × clamp(throttle.instance_fade_modifier, 0.001, 1)`;
  `alpha = clamp((pixels − end) / (start − end), 0, 1)` (step function when start == end). `alpha == 0` → not
  submitted. The alpha is applied as a stipple pattern, not blending. There are no mesh LODs for instances.
* MCC-only occlusion culling (`structure_instances_submit_occlusion_queries_mcc 0x1802AB730`, called from
  `render_albedo` after the sky when the view has a window): for flagged instances whose bounding sphere does not
  contain the camera (`(√3·radius)² <= distance²`) a 36-index box is drawn inside a D3D query with the instance's
  compression bounds and matrix. A previewer does not need it.

### 2.7 Per-cluster selections that change what is drawn

| Cluster field `[tag]` (sbsp `clusters`) | Used for |
|---|---|
| `mesh index` | the cluster's mesh (and, through it, the instance buckets) |
| `scenario sky index` (and the zone-set PVS copies, §4) | which sky object is visible |
| `atmosphere index` | atmosphere settings + blending (§5). **−1 in every loose kit sbsp**; the authoring data is in the scenario (§5 D.1.3, §11) |
| `camera fx index` | sbsp `camera fx palette` entry (§7) |
| `weather` | weather palette (§9) |
| `flags`: is the sky, decorators are lit | §4, §9 |
| `decorator groups`, `cluster cubemaps` | §9 |

---

## 3. Lightmaps

### 3.1 Tags and references

| Group | Tag | Role |
|---|---|---|
| `scenario` | field `new lightmaps` (Ares name; +1720 in MCC) | reference to the `scenario_lightmap` |
| `scenario_lightmap` (`sLdT`) | `per-pxiel lightmap BSPs[]`, `per-vertex lightmap BSPs[]` → `Lbsp` references; `airprobes`, `scenery probes`, `device machine probes`; an obsolete inline `lightmap BSP's` block | level-wide probes + per-BSP data references `[tag]` definitions; MCC reads the two reference blocks (`0x18024EBC8`) — Ares' inline block layout is the older cache format |
| `scenario_lightmap_bsp_data` (`Lbsp`) | per BSP | everything in §3.2–3.5 |

`Lbsp` fields in engine order (Ares `scenario/scenario_lightmap_definitions.h:96`; MCC offsets confirmed in
`0x18024E94C`/`0x180280718`/`0x18028048C`): `flags`, `bsp reference index` (+2), `structure BSP import checksum` (+4),
`compression vectors[18]` (+8), `lightprobe texture reference` (+224), `dominant light intensity texture reference`
(+240), `bsp per-vertex data` (+256), `clusters` (+268), `instances` (+280), `probes` (+292), `imported geometry`
(+304).

### 3.2 Per-pixel lightmap: textures, encoding, decode

Binding (`submit_extern_texture`, Ares `render_methods/render_method_submit.cpp:555–653`; MCC `0x180288510`, same
rule: image 0, `depth == 8` test on the bitmap's depth byte, constants from Lbsp +8/+32/+56, +80/+104/+128,
+152/+176/+200):

| Extern | Bitmap | Sampler (HLSL `hlsl_constant_persist.fx:137–138`) | Addressing / filter |
|---|---|---|---|
| `lightprobe_texture` | `Lbsp.lightprobe texture reference`, **image 0** | `lightprobe_texture_array`, pixel slot 13, `_2D_ARRAY` in the DX11 build | clamp; `_sampler_filter_lightprobe_texture_array` |
| `dominant_light_intensity_map` | `Lbsp.dominant light intensity texture reference`, **image 0** | `dominant_light_intensity_map`, pixel slot 14, `_2D_ARRAY` | wrap; same filter |

* One atlas per BSP: the renderer always binds image 0 and the lightmap UV addresses the whole atlas. The
  per-cluster/per-instance `lightprobe texture array index` is **not read by the renderer** (grep over Ares: its only
  readers are the CPU sampler `geometry/geometry_sampling.cpp:301,2026–2047` and a collision debug view); the
  `per-pixel seperate`/`shared` policies are lightmapper packing choices.
* Layers: the lightprobe image has **depth 8** when DXT-compressed (`lightmap_dxt_image_count = 8`) or **depth 4**
  when not (`lightmap_count = 4`); the engine sets the bool `p_lightmap_compress_constant_using_dxt` from
  `depth == 8`. The dominant-intensity image has depth 2 (compressed) or 1.
* Constants when compressed: `p_lightmap_compress_constant_0 = (cv[0].i, cv[2].i, cv[4].i, 0)`,
  `_1 = (cv[6].i, cv[8].i, cv[10].i, 0)`, `_2 = (cv[12].i, cv[14].i, cv[16].i, 0)` with `cv = Lbsp.compression vectors`
  (only the `i` of the even entries is used).

Decode — HLSL `lightmap_sampling.fx`, `sample_lightprobe_texture(lightmap_texcoord, out sh[4], out dir, out intensity)`:

```
fetch layer k of T at uv:   DX11:  T.Sample(s, float3(uv, k))        (TFETCH_3D, utilities.fx:22: z = int(k + 0.5))
decode_bpp16_luvw(v0, v1, range):   L = v0.a * v1.a * range;   return ((v0.rgb + v1.rgb) * 2 - 2) * L
sh[0] = decode(lp[0], lp[1], c0.x)      -- L0   (RGB)
sh[1] = decode(lp[2], lp[3], c0.y)      -- L1 terms (RGB each)
sh[2] = decode(lp[4], lp[5], c0.z)
sh[3] = decode(lp[6], lp[7], c1.x)
intensity = decode(di[0], di[1], c1.y)  -- dominant light colour (RGB)
dir = normalize( 0.212656 * (-sh[3].r, -sh[1].r, sh[2].r) + 0.715158 * (-sh[3].g, -sh[1].g, sh[2].g) + 0.0721856 * (-sh[3].b, -sh[1].b, sh[2].b) )
uncompressed (only under DEBUG_UNCOMPRESSED_LIGHTMAPS): sh[k] = lp[k].rgb, intensity = di[0].rgb, same dir
```

So the "HDR scale" is per coefficient: five scalars taken from the Lbsp's compression vectors. The dominant
light **direction is not stored**; it is the luminance-weighted L1 vector.

Use in `static_per_pixel_ps` (HLSL `entry_points.fx:472–520`): `pack_constants_texture_array_linear(sh)` →
`lighting_constants[0] = sh[0]`, `[1..3] = (sh[3].c, sh[1].c, -sh[2].c)` per channel (HLSL `spherical_harmonics.fx:55`);
`prt_ravi_diff = (1, 1, 1, dot(normal, dir))`; then
`calc_output_color_with_explicit_light_linear_with_dominant_light` (`entry_points.fx:275`):

```
diffuse = ravi_order_2_with_dominant_light(bump_normal, constants, dir, intensity)     -- spherical_harmonics.fx:130
        = ( 0.886227 * (C0 - 0.2820948 * I)  -  2 * 0.511664 * dot(N, C1..3 - dir_eval.zxy * I.c) ) / pi
          + max(dot(dir, N), 0) * I * 0.281                  with dir_eval = -0.4886025 * (dir.y, dir.z, dir.x)
material model (CALC_MATERIAL) gets the 4 linear constants (zero-padded to 10), dir and I as the analytical light
color = diffuse * albedo + specular + self_illum * ILLUM_SCALE + envmap
out.rgb = (color * extinction + inscatter * BLEND_FOG_INSCATTER_SCALE) * g_exposure.r
```

Albedo and normal are read back from the albedo pass targets (`get_albedo_and_normal` with the `texaccum`/`normal`
externs) exactly as for objects.

### 3.3 Lightmap UVs

| Geometry | Where the UV stream comes from `[read]` |
|---|---|
| Cluster mesh | the mesh's `vertex buffer indices[1]` (lightmap UV usage) **in the Lbsp's imported geometry** (Ares `render_mesh.cpp:515`) |
| Instance, per-pixel | `imported geometry.per_instance_lightmap_texcoords[instance.lightmap texcoord block index].vertex buffer index` (Ares `render_structure.cpp:1162`) — one UV buffer per placed instance, same vertex order as the definition's mesh |

In a cache build these are unorm16×2 buffers. Loose-tag carriers: Appendix A.

### 3.4 Per-vertex lightmap

Stream layout (5 × RGBA8) and decode — HLSL `entry_points.fx:656–724`, `static_per_vertex_vs`:

```
inputs TEXCOORD3..7 = light_intensity, c0, c1_1, c1_2, c1_3          (PC: stored unsigned, v = 2*v - 1)
each:  rgb *= exp2(a * 31.75)
probe RGB rows = (c0.c, c1_1.c, c1_2.c, c1_3.c);   dominant intensity = light_intensity.rgb
PS: dir = normalize( (0.212656 * R.wyz + 0.715158 * G.wyz + 0.0721856 * B.wyz) * (-1, -1, 1) )
    pack_constants_linear -> same lighting function as per-pixel
```

The buffer is the render geometry's vertex buffer number `bsp per-vertex data[i].light probe vertex buffer index`
(MCC `0x18024ECD8` → `render_geometry_get_vertex_buffer(get_render_geometry(Lbsp.bsp reference index), index)`),
one per cluster or instance that uses it. The loose-tag source of the same numbers is
`bsp per-vertex data[i].lightprobe data[]` (per vertex: dominant intensity RGB + 4 terms × RGB) `[tag]` definitions;
see Appendix A for what is present.

### 3.5 Single-probe instances and PRT

`Lbsp.probes[]` (72 bytes; MCC layout read in `0x18028048C`: dominant direction = 3 halfs @0, dominant intensity =
3 halfs @8, 27 SH halfs @16 = 9 red, 9 green, 9 blue). The probe is converted with `half_to_real`, pushed through
`c_lighting_interface::calculate_and_set_ravi_constants(r, g, b, 1.0)` and
`set_object_dominant_light_direction_and_intensity` — i.e. exactly the object lighting constants — and the part
draws with `static_sh`, or the PRT entry point matching the mesh's PRT stream when the instance's policy is
`single-probe`. Kit example `[tag]`: jungle BSP 000 has 359 probes and `PRT Ambient` definition meshes (→
`static_prt_ambient`); guardian has none.

### 3.6 No lightmap: default lighting

`c_lighting_interface::setup_default_lighting` (Ares `render/lighting_interface.cpp:496`; MCC `0x1802992EC`):

* if the view has a visible sky object (first entry of the frame's sky list) with a model and render model: SH =
  the **sky render model's default lightprobe** (render_model `SH red/green/blue`, 16 floats each at +244/+308/+372
  in MCC, 9 used), dominant light = `calculate_dominant_light_from_lightprobe` of the same;
* else: the hard-coded default probe (`c_geometry_sampler::m_default_lightprobe_sample`) with dominant direction
  straight down, white.

Parts then draw with `static_sh` and those object-style constants. The same call is made before the transparent
pass whenever any active BSP lacks a lightmap (Ares `render/render_transparents.cpp:712`).

### 3.7 Sun / analytical light

* Lightmapped surfaces: the analytical light is the lightmap's dominant light (§3.2); no global sun constant is
  used by `static_per_pixel`/`static_per_vertex`.
* `get_sun_constants_from_sky(scenario sky index, &intensity, &direction)` (Ares `sky_atm/atmosphere.cpp:353`):
  default white / straight down; if the sky scenery's render model has `sky lights` (Ares `lightgen_lights`), the **last** element gives
  `direction` and `intensity = light.intensity × light.solid_angle × 0.2 × c_lights_view::g_render_light_intensity`.
  Readers: decorators (`setup_sun_constants` → `k_vs_decorators_sun_direction/color`, Ares `render_structure.cpp:658`)
  and the atmosphere (`c_atmosphere_fog_interface::get_sun_parameters`, which uses the scenario BSP reference's
  `default sky` unless the atmosphere setting overrides the sun — §5).

### 3.8 Probe data stored for objects (list only; round 2)

| Data | Where |
|---|---|
| Air probes | `scenario_lightmap.airprobes` (position, name, 9×3 SH halfs, dominant light) |
| Scenery probes | `scenario_lightmap.scenery probes` (object id → probe) |
| Device machine probes | `scenario_lightmap.device machine probes` (object id, bounds, probes with positions) |
| Per-instance single probes | `Lbsp.probes` |
| CPU lightmap sampling for objects standing on structure | `c_geometry_sampler` (Ares `geometry/geometry_sampling.cpp`), which reads the lightprobe bitmaps on the CPU, here using `lightprobe texture array index` |
| Sky default probe | sky render model `SH red/green/blue` |

### 3.9 Loose kit tags vs a cache build

Inspected: `levels\multi\guardian` (1 BSP) and `levels\solo\010_jungle` (13 BSPs); kit-wide counts where stated.
Full tables are in Appendix A (A.2–A.4, A.9).

| Question | Answer `[tag]` |
|---|---|
| Does the scenario reach lightmap data? | Yes. `scenario` → `…_faux_lightmap.scenario_lightmap` → `per-pxiel lightmap BSPs[i]` → one `scenario_lightmap_bsp_data` per BSP (guardian 1, jungle 13, in scenario BSP order; `bsp reference index` = BSP index; `structure BSP import checksum` equals the sbsp's `import info checksum` in all 14). The old inline `lightmap BSP's` block is empty in 43 of 46 kit lightmaps (3 test/reference levels still use it). |
| Per-vertex set (§2.1 set 1)? | **Absent.** `per-vertex lightmap BSPs[]` references `…_per_vertex_all.scenario_lightmap_bsp_data`, and no such file exists in the kit (`find -iname "*per_vertex*"`: 0 files; 38 of 46 lightmaps dangle, 5 have no element). So with kit tags every BSP is state 0 (per-pixel set) or state 2 (none). |
| Lightprobe bitmaps present and decodable? | **Yes.** Per BSP one `…_16f_lp_array_dxt5.bitmap` (1 image, type `array`, `dxt5`, **depth 8**, no mips, curve `linear`) and one `…_intensity_dxt5.bitmap` (depth **2**). Guardian 1024²: 8,388,608 and 2,097,152 bytes of `processed pixel data` = 8 and 2 layers of BC3. Kit-wide 131 pairs, all with this shape (sizes 4² … 1536²). `extract-bitmap` writes a BC3 2D-array DDS (arraySize 8 / 2) and a coherent atlas. The engine's `depth == 8` test (§3.2) is therefore true for every kit lightmap. |
| Compression scales present? | Yes: `compression vectors[0,2,4,6,8].i` non-zero, everything else 0 (guardian 48.23, 35.25, 51.11, 49.68, 131.22; jungle 000 4.52, 3.35, 3.04, 2.83, 8.85) — exactly the five scalars §3.2 uses. Lbsp `flags` = compressed, relightmapped. |
| One atlas per BSP? | Yes: `lightprobe texture array index` is 0 or −1 in all 134 kit Lbsps (never ≥ 1). |
| Lightmap UVs for clusters? | In the **Lbsp** only: `imported geometry/per mesh temporary[m]/raw vertices[]/lightmap texcoord` (float2 in [0, 1)). The sbsp's own raw vertices have (0, 0) on every vertex (guardian 0 of 76,802 non-zero). |
| Lightmap UVs for per-pixel instances? | `imported geometry/per_instance_lightmap_texcoords[k]/texture coordinates[]` (raw-vertex elements with only `lightmap texcoord` filled), `k` = the sbsp instance's `lightmap texcoord block index`; one element per `per-pixel shared` instance, vertex count = the definition mesh's vertex count in the Lbsp copy (guardian 51 elements, 12,176 vertices). |
| Per-vertex lighting? | `bsp per-vertex data[i]/lightprobe data[]`: per vertex 3 + 12 half floats (dominant intensity RGB; 4 terms × RGB), one element per `per-vertex` instance, sized to the Lbsp copy's vertex count (guardian 426 elements / 111,447 vertices). No cluster uses it in the kit (`clusters[].pervertex block index` = −1 everywhere). |
| Single probes? | `probes[]` (9 × 3 SH halfs + dominant direction + intensity): guardian 0, jungle 000 359; indexed by `instances[].probe block index`. Jungle definition meshes carry `PRT Ambient` data, so §2.3's PRT narrowing is live there. |
| Which record does an instance get? | Follows the sbsp instance's `lightmapping policy` without exception in 14 BSPs: `per-vertex` → per-vertex block; `per-pixel shared` → array index 0 + per-instance UVs; `single-probe` → probe. (`per-pixel seperate` does not occur.) Guardian has 8 collision-only instances with no record at all. |
| Vertex/index **buffers** present? | **No.** `render geometry/api resource` and `imported geometry/api resource` are null; every `vertex buffer indices` entry is 0, `index buffer index` −1, `light probe vertex buffer index` 0, `per_instance_lightmap_texcoords[].vertex buffer index` 0. The same data is present as blocks (above). |
| Is the Lbsp geometry the sbsp geometry? | Same meshes, parts, sub-parts and index counts, but **vertex counts differ on some meshes** (guardian 21 of 238; jungle 010 39 of 92) because the lightmapper splits vertices along chart seams. The lighting blocks are sized to the Lbsp copy. |
| Byte order | `bitmaps[0]/more flags` has `xbox360 byte order` on 128 of 131 pairs, but the BC3 blocks read as little-endian (Appendix A.4.3, statistical test) and the tag shell's decode is coherent. |

What that means for a previewer `[inferred]` from §2–§3 plus the rows above:

1. Decide per BSP as the engine does (§2.1) using the per-pixel set only: Lbsp found by `bsp reference index`, checksum equal, mesh count equal, both bitmap references resolve → lightmapped; else default lighting (§3.6).
2. When lightmapped, **draw the Lbsp's `imported geometry`** (positions, UVs, tangent frames, indices from its `per mesh temporary`), not the sbsp's — that is what the engine draws, and it is the only copy the lighting blocks line up with. Materials, clusters, instances, transforms still come from the sbsp (shared mesh/part indices).
3. The "vertex buffer exists" tests of §2.3 cannot be evaluated on loose tags (all indices are placeholders): treat a non-empty `lightprobe data` / `texture coordinates` block as "buffer exists".
4. Per-vertex stream: feed the half floats straight in as the decoded values of §3.4 (`dominant intensity`, `c0`, `c1_1`, `c1_2`, `c1_3` per channel); the RGBA8-with-exponent packing is the cache build's encoding of the same numbers `[inferred]` (the packer was not read).
5. Upload the two bitmaps as BC3 2D arrays, linear (not sRGB), no mips, and supply the five scales.

---

## 4. Sky

| Fact | Evidence |
|---|---|
| A sky is an ordinary **scenery object** referenced from scenario `skies[]` (fields `sky`, `name`, `active on bsps`; Ares `sky_references`); anything else is rejected ("Sky objects need to be scenery objects") | `[read]` Ares `scenario/scenario_sky.cpp:107–140` (`c_scenerio_sky_objects_helper::create_sky_object`) |
| There is **no sky render method** in Halo 3: the kit has 13 `render_method_definition` tags (beam, contrail, cortana, custom, decal, foliage, halogram, light_volume, particle, shader, skin, terrain, water) and no sky one; sky materials are ordinary render methods | `[tag]` `tags\shaders\*.render_method_definition` (directory listing); the three sky render models of guardian and jungle use only `.shader` materials (6, 10, 6) and each has 200 `sky lights` (A.1.3) |
| One object per sky reference is created at map load with `_new_object_sky_visibility_bit`, identifier source `sky`, optional scenario object name | `[read]` same function |
| The sky object "lives" in the clusters whose **attached sky index** equals its sky index: `scenario.zone sets[zs].zone_set_pvs_index → zone set pvs.structure_bsp_pvs[n].cluster_attached_sky_indices[cluster]` (n = number of active BSP bits below this BSP) | `[read]` Ares `scenario/scenario_sky.cpp:146–165`, `scenario/scenario_definitions.cpp:58` |
| During the camera visibility pass, sky objects found in visible clusters are not added as objects but appended to the frame's `skies` list (once each) | `[read]` Ares `visibility/visibility_collection_objects.cpp:156–169` |
| **Only `skies[0]` is drawn** | `[read]` `c_visibility_collection::expand_sky_object`, Ares same file :240 |
| The sky draws three times, each a full object submit of that one object: albedo (stage 1e), static lighting (stage 4d), transparents (stage 10a) | `[read]` `c_object_renderer::submit_and_render_sky`, Ares `render/render_objects.cpp:331`; MCC `0x1802B193C` called with 0 and 1 from `render_albedo`/`render_static_lighting` |
| Transform: **world space, no camera-relative translation, scale 1**. It is added as a root object at the world origin with radius 999999 and full alpha; `render_sky_modify_node_matrices` is a stub returning true and `render_sky_get_scale()` returns 1.0 | `[read]` Ares `render/render_sky.cpp:74–101`, `visibility_collection_objects.cpp:248–258` |
| Depth: no special case in the sky path — it is drawn after structure in the albedo pass with the same depth state and projection as other objects, so it relies on its real size and the view's far plane | `[read]` (negative: `submit_and_render_sky` and `render_sky.cpp` read in full; no depth, viewport or projection call) |
| Sky transparents sort behind everything: sort offset + 100000 | `[read]` Ares `render/render_objects.cpp:695` |
| Sky lighting: the object-lighting refresh has an `object_is_sky` branch that reads the sky's own render model (its default lightprobe) instead of sampling the level | `[read]` Ares `render/render_objects_static_lighting.cpp:1335` (branch entry read, not the whole function) |
| The sky supplies the level's default lighting and the sun (§3.6, §3.7) | `[read]` |
| `render_sky` debug global gates it | `[read]` Ares `render/render_objects.cpp:723` |

Per-cluster/zone selection for a previewer `[inferred]` from the above: the sky to draw for a camera position is the
sky whose index is attached to a visible cluster; with loose tags, the sbsp cluster's own `scenario sky index`
field is the authoring-side value from which the zone-set PVS arrays are built (Appendix A says whether the PVS
arrays exist in loose scenarios). Sun and lens flares: §9.

---

## 5. Atmosphere and fog

*Part D. Section numbers inside this part are local: a reference such as "section 1.4" or "§1.3" below means D.1.4 / D.1.3.*

**Editor's notes on this part (from the main pass, `tool.exe.i64` read after this part was written):**

- (1) Open question D.9.1 is closed. The tool-side skya postprocess is `c_sky_atm_parameters_postprocess` — MCC `tool.exe` `0x140A86270` (`tag_get('skya')`), which per setting calls `c_atmosphere_setting::validate_parameters` (`0x140A864D0`) and `c_atmosphere_fog_interface::precompute_scattering_coefficients` (`0x140AE6BD0`; same literals as D.3.1: 2.545e25, 248.05023, 1.06, 19.73921, 0.7629, 0.434·π·c = 8.9694953e-17, 0.434·0.5·c = 1.4275395e-17, λ 300…800 step 5, tables of 501/501/51 points). So the β vectors are tool output and D.3.1 is the rule to port.
- (2) What the postprocess writes before the precompute `[read]`: root — `Distance falloff power` → 2 if |v| < 0.001; `Falloff start distance` → 5 if < 0.001; `Cluster search radius` → 25 if < 0.001; `Transparent sort distance` → 100 if < 0.001; each setting — `Max Fog Thickness` → **65535** if |v| < 0.001 (this is what an old-layout tag without the field gets), `runtime weight` = 0. Then (cache build only) root clamps: `Texture repeat rate` [0.1, 100], `Distance between sheets` [0.1, 10000], `Depth fade factor` [1e-5, 10], `Cluster search radius` [1, 50], `Falloff start distance` [0.1, 10], `Distance falloff power` [0.1, 10], `Transparent sort distance` [0.1, 65535].
- (3) `validate_parameters` clamps per setting `[read]`: `Pitch` [0, 90], `Heading` [0, 360], `Color` [0, 1] per channel, `Intensity` [0, 65536], `Sea Level` [−65536, 65536], `Rayleign Height Scale` and `Mie Height Scale` **[0.01, 65536]**, `Rayleigh Multiplier` and `Mie Multiplier` [0, 1000], `Sun Phase Function` **[0, 0.95]**, `De-saturation` [0, 1], `Distance Bias` [−65536, 65536], `Max Fog Thickness` [0.1, 65536], `Sheet density` [0, 10000]. A previewer must apply these to loose values before D.3.1/D.3.3 (they remove the zero/negative height-scale hazard noted in D.4.1).


Marks: `[read]` = engine code read (Ares `file:line`, and/or function + address in an IDA database), `[tag]` = kit tag + field, `[inferred]` = deduction, reason given. "dll" = `halo3.dll.i64` (current MCC game, stripped), "x360" = `halo3_cache_debug.xex` (2007 debug build with symbols). Ares paths are under `/Users/camden/Source/MonkeyNuts/Ares/source/`. HLSL names are the kit `tags\shaders\*.hlsl_include` files as extracted to `r1-h3/hlsl/` (`atmosphere_fx` = `atmosphere.fx`).

### D.0 Summary

- Halo 3 fog is **one analytic single-scattering model (Rayleigh + Mie, Hoffman/Preetham style) evaluated per vertex** inside the vertex shader of every lit entry point. The VS outputs `extinction` (rgb) and `inscatter` (rgb); the PS applies `out = (lit * extinction + inscatter * BLEND_FOG_INSCATTER_SCALE) * g_exposure.r`. There is **no full-screen atmosphere pass**. `[read]` §4
- The constants are **7 float4 in one VS constant block** (`AtmosphereVS`), set once per view from a per-frame **weighted blend of the skya `atmosphere settings` of the clusters around the camera**, and overridden per draw by two render-method flags ("don't fog me", "use custom setting"). `[read]` §2–3
- **Patchy fog** is the only screen-space fog: one full-screen quad, 8 noise "sheets" summed in the pixel shader, queued as a transparent. `[read]` §5
- **Planar fog is dead** in Halo 3 (tag groups survive, no code, no tags). The only other fog is the **underwater full-screen pass** (water renderer). `[read]` §6

#### D — Function map (what was checked where)

| Function | Ares | dll (current MCC) | x360 |
|---|---|---|---|
| `c_atmosphere_fog_interface::disable_atmosphere` | `sky_atm/atmosphere.cpp:336` | `0x1801C49DC` decompiled | `0x82901AC0` name |
| `get_sun_constants_from_sky` | `atmosphere.cpp:353` | `0x1801C4A24` decompiled | – |
| `::get_sun_parameters` | `atmosphere.cpp:389` | `0x1801C4B6C` decompiled | `0x82901B40` name |
| `::get_atmosphere_setting` | `atmosphere.cpp:421` | `0x1801C4DE0` decompiled | `0x82902300` name |
| `::accumulate_atmosphere_settings` | `atmosphere.cpp:476` | `0x1801C4F44` decompiled | `0x82902560` name |
| `::compute_cluster_weights` | `atmosphere.cpp:528` | `0x1801C51C4` decompiled | `0x829029D0` name |
| `::populate_atmosphere_parameters` | `atmosphere.cpp:750` | `0x1801C5534` decompiled | `0x82902ED8` name |
| `::set_constant` | `atmosphere.cpp:765` | `0x1801C55C0` decompiled | `0x82902FD0` name |
| `::set_atmosphere_constants_by_index` | `atmosphere.cpp:848` | `0x1801C5888` decompiled | `0x82903240` name |
| `::precompute_scattering_coefficients` | `atmosphere.cpp:889` | **absent** (see §3.1) | `0x82903380` constants + calls read |
| `::compute_scattering` (CPU twin of the shader) | `atmosphere.cpp:1133` | not located | – |
| `c_player_view::render` | `render/views/render_player_view.cpp:1386` | `0x180285378` decompiled (atmosphere part) | name |
| `c_player_view::queue_patchy_fog` | `render_player_view.cpp:936` | `0x18028431C` decompiled | – |
| `c_patchy_fog::render_patchy_fog` | `render/render_patchy_fog.cpp:206` | `0x18029CF98` constants/ids/calls read (Hex-Rays fails on it) | `0x8248A580` name |
| `render_method_submit_volatile_per_shader` | `render_methods/render_method_submit.cpp:1802` | `0x18028A3F0` decompiled (atmosphere part) | – |

Globals in dll: `m_last_custom_index` = `dword_1808A2F74`, `m_default_parameters` = `0x180A5D7B0` (124 bytes). `[read]`

**MCC vs Ares:** every function above that was decompiled in the dll matches Ares statement for statement, with two differences: (1) `set_constant` lost its `fogged` argument (dll: `(parameters, _, vs)`), (2) `get_sun_constants_from_sky` no longer multiplies by `c_lights_view::g_render_light_intensity` (Ares `atmosphere.cpp:378`; that global is `1.0f`, `render/render_lights.cpp:127`), so the value is the same. `[read]`
**MCC vs x360 (names only, bodies not diffed):** the 2007 build has `c_atmosphere_fog_interface::m_enabled`, `set_shared_constants`, a global `render_patchy_fog_enabled`, and `c_patchy_fog::render_patchy_fog` calls `populate_atmosphere_parameters` itself. MCC wins; none of that exists in Ares/dll. `[read: x360 name list and xrefs]`

---

### D.1 Definitions

#### D.1.1 `sky_atm_parameters` (`skya`), root — 76 bytes
`[read]` Ares `sky_atm/sky_atm_definitions.h:77-94`; `[tag]` `definitions/halo3_mcc/sky_atm_parameters.json`.

| Off | Tag field | Ares member | Used by |
|---|---|---|---|
| 0x00 | `Flags` (word): bit0 `Lock Effects To Nearest Cluster` | `m_sky_atm_flags` | effect weights only (§2.2) |
| 0x04 | `Fog Bitmap` (bitm) | `m_patchy_fog_texture` | patchy fog noise texture; NONE = no patchy fog |
| 0x14 | `Texture repeat rate` | `m_texture_periodicity` | patchy fog UV scale |
| 0x18 | `Distance between sheets` | `m_distance_between_sheets` | patchy fog sheet spacing (world units) |
| 0x1C | `Depth fade factor` | `m_depth_fade_factor` | patchy fog soft intersection |
| 0x20 | `Cluster search radius` | `m_cluster_search_radius` | cluster blend (§2.2) |
| 0x24 | `Falloff start distance` | `m_falloff_start_distance` | cluster blend |
| 0x28 | `Distance falloff power` | `m_distance_falloff_power` | cluster blend |
| 0x2C | `Transparent sort distance` | `m_transparent_sort_distance` | patchy fog transparent sort |
| 0x30 | `Transparent sort layer` (char enum invalid/pre-pass/normal/post-pass) | `m_transparent_sort_layer` | patchy fog transparent layer |
| 0x34 | `atmosphere settings` block (max 128) | `m_atmosphere_settings` | §1.2 |
| 0x40 | `underwater settings` block | `m_underwater_settings` | §6 |

#### D.1.2 `atmosphere settings` element — 164 bytes
`[read]` `sky_atm_definitions.h:32-66`; accumulate offsets confirmed in dll `0x1801C4F44`.

| Off | Tag field | Ares member | Meaning in code |
|---|---|---|---|
| 0x00 | `Flags` (word): bit0 `Enable Atmosphere`, bit1 `Override Real Sun Values`, bit2 `Patchy Fog` | `m_atmosphere_flags` | bit0 off ⇒ setting contributes nothing; bit2 gates the 3 patchy fields |
| 0x04 | `Name` (string_id) | `m_name` | convenience only |
| 0x08 | `Pitch [0 to 90]` (degrees) | `m_dominant_light_theta` | **polar angle from +Z**, not elevation (§3.2) |
| 0x0C | `Heading [0 to 360]` (degrees) | `m_dominant_light_phi` | azimuth from +X toward +Y |
| 0x10 | `Color` (rgb) | `m_dominant_light_color` | chromaticity of the override sun |
| 0x1C | `Intensity` | `m_dominant_light_intensity` | CIE Y of the override sun |
| 0x20 | `Sea Level` (world units) | `m_reference_datum_plane` | height 0 of the density falloff |
| 0x24 | `Rayleign Height Scale` | `m_rayleigh_height_scale` | H_R |
| 0x28 | `Mie Height Scale` | `m_mie_height_scale` | H_M |
| 0x2C | `Rayleigh Multiplier` | `m_rayleigh_multiplier` | scales β_R |
| 0x30 | `Mie Multiplier` | `m_mie_multiplier` | scales β_M |
| 0x34 | `Sun Phase Function` | `m_hg` | Henyey-Greenstein g |
| 0x38 | `De-saturation` | `m_desaturation` | lerp of each β vector to its mean |
| 0x3C | `Distance Bias` (world units) | `m_distance_bias` | added to the eye→vertex distance |
| 0x40 | `Max Fog Thickness` | `m_max_fog_thickness` | clamp on the biased distance |
| 0x44 | `beta_m*!` (vec3) | `m_beta_m` | **runtime**: Rayleigh total β (R,G,B) |
| 0x50 | `beta_p*!` | `m_beta_p` | **runtime**: Mie total β |
| 0x5C | `beta_m_theta_prefix*!` | `m_beta_m_angular_prefix` | **runtime**: Rayleigh angular prefix |
| 0x68 | `beta_p_theta_prefix*!` | `m_beta_p_angular_prefix` | **runtime**: Mie angular prefix |
| 0x74 | `Sheet density` | `m_patchy_fog_density` | patchy fog (needs bit2) |
| 0x78 | `Full intensity height` | `m_full_intensity_height` | patchy fog, relative to Sea Level |
| 0x7C | `Half intensity height` | `m_half_intensity_height` | patchy fog |
| 0x80 | `Wind direction` (vec3, units/s) | `m_wind_direction` | patchy fog drift |
| 0x8C | `Weather effect` (effe) | `m_effect_tag` | weather particles (not fog) |
| 0x9C | `runtime weight!~` | `m_weight` | written every frame by `compute_cluster_weights` |
| 0xA0 | `runtime effect weight!~` | `m_effect_weight` | written every frame |

`underwater settings` element (20 bytes): `Name` (string_id), `Murkiness`, `Fog Color`. `[read]` `sky_atm_definitions.h:68-75`.

**The four β vectors are zero in every loose kit tag** — 158 settings in all 44 `.sky_atm_parameters` under `~/Halo/halo3_mcc/tags` dumped with `blam-tag-shell inspect --json --all --full`; all 158 show `beta_m = 0,0,0`. `[tag]` The engine reads them as already filled (§3.1), so **a loose-tag previewer must compute them itself**.

**Layout versions.** Loose skya tags are saved in several older layouts and upgraded on load: some lack the root `Flags`, some have `runtime effect datum index` (long) + `runtime weight` in place of the two runtime reals, and 6 settings in 3 tags (`levels\multi\salvation\sky\salvation`, `levels\multi\cyberdyne\sky\cyberdyne`, `levels\reference\lighting_reference\sky\lighting_reference`) have **no `Max Fog Thickness`** (salvation has older fields `Volume Center / Half Intensity Offset / Density Multiplier`). `[tag]` What the upgrade writes for the missing field is an open question (§9.1); of the 152 that have it: 65536 ×107, 65535 ×10, others 15–500000.

#### D.1.3 Where it is referenced and how a cluster picks a setting

| Step | Field | Source |
|---|---|---|
| scenario → skya | `scenario.atmospheric` (tag ref `skya`) — Ares `scenario::global_atmosphere_settings` | `[read]` `scenario/scenario_definitions.h:333`; `[tag]` |
| scenario palette | `scenario.atmosphere` block (`structure_bsp_atmosphere_palette_block`, 8 bytes: `name` string_id, `Atmosphere Setting Index` short) | `[read]` `scenario_definitions.h:306`; dll reads its count at scenario `+1264` (= offset computed from the definitions JSON) |
| per-cluster authoring data | `scenario.scenario cluster data[bsp].atmospheric properties*[cluster].type` (short block index into the scenario palette) | `[tag]` |
| what the **engine** reads | `sbsp.clusters[c].atmosphere index*` (char, cluster `+0x19`) → `sbsp.atmosphere palette*[i].Atmosphere Setting Index` (u16 at `+4`) → `skya.atmosphere settings[index]` | `[read]` `get_atmosphere_setting` `atmosphere.cpp:421-474`, dll `0x1801C4DE0`; structs `structures/structure_bsp_definitions.h:117,205-211,265` |

**Loose tags do not carry the sbsp side.** Across all 143 kit `levels\**\*.scenario_structure_bsp`: `atmosphere index` is −1 in all 2,320 clusters (0 non-negative; control: the same query on `scenario sky index` returns 422 non-negative) and no sbsp has an `atmosphere palette` element (0 `Atmosphere Setting Index` fields in sbsps, 95 in scenarios). `[tag]` (`blam-tag-shell find levels --group scenario_structure_bsp --field-name … --regex …`). So the sbsp fields are baked from the scenario at map build. `[inferred]` (tool not read.) **For loose tags a previewer must resolve:**

`cluster c of bsp b` → `scenario.scenario cluster data[entry whose bsp^ == b].atmospheric properties[c].type` → `scenario.atmosphere[type].Atmosphere Setting Index` → `skya.atmosphere settings[index]`; `type == NONE` ⇒ `settings[0]` (engine rule for index NONE, §2.1).

Caveat `[tag]`: the per-bsp cluster-data count can disagree with the sbsp (guardian: 25 entries vs 26 clusters); how tool reconciles is open (§9.3).

#### D.1.4 Real values `[tag]`

Root block:

| Tag | Fog Bitmap | repeat | sheet dist | depth fade | search R | falloff start | power | sort dist | sort layer | settings |
|---|---|---|---|---|---|---|---|---|---|---|
| `levels\multi\guardian\sky\guardian` | `levels\solo\100_citadel\sky\bitmaps\clouds_high_detail_1` | 6 | 2 | 0.02 | 25 | 5 | 2 | 100 | invalid | 1 |
| `levels\solo\010_jungle\sky\jungle_atmosphere` | NONE | 0 | 0 | 0 | 8 | 2 | 3 | 100 | invalid | 7 |
| `levels\solo\050_floodvoi\sky\floodvoi` | `levels\solo\050_floodvoi\sky\bitmaps\fog_layered` | 2 | 5 | 0.2 | 12 | 4 | 2 | 10 | normal | 7 |
| `levels\multi\snowbound\sky\snowbound` | NONE | 0 | 0 | 0 | 25 | 5 | 2 | 100 | – (old layout) | 1 |

Settings (`fl` = Flags; `θ/φ` = Pitch/Heading; `I` = Intensity; `Hr/Hm` = Rayleigh/Mie height scale; `Kr/Km` = multipliers; `g` = Sun Phase Function; `full/half` = patchy heights):

| Tag[i] name | fl | θ/φ | Color | I | Sea | Hr | Hm | Kr | Km | g | desat | bias | maxT | density | full/half | wind |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| guardian[0] forest_base | 0x7 | 56/30 | .169,.780,.580 | 0.95 | −10 | 100 | 25 | 0.08 | 2.5 | 0.75 | 1 | −20 | 65535 | 500 | 18.5/19.75 | 0,0.2,0.1 |
| jungle[0] misty_fog | 0x3 | 58/240 | .278,.369,.412 | 0.8 | 5 | 10 | 0.6 | 0.4 | 0.05 | 0.1 | 0.8 | −1 | 65536 | 0 | – | – |
| jungle[1] light_fog_and_haze | **0x1** | (58/240) | – | (2) | 0 | 8 | 0.5 | 0.6 | 0.05 | 0.5 | 0.1 | −4 | 65536 | 0 | – | – |
| jungle[2] light_haze | 0x3 | 58/240 | .977,.941,.812 | 1 | 0 | 10 | 0.7 | 0.15 | 0.05 | 0.3 | 0.2 | −4 | 65536 | 0 | – | – |
| jungle[3] fog_grunt_camp | 0x3 | 58/240 | .977,.941,.812 | 0.7 | −0.35 | 200 | 0.5 | 0.1 | 0.2 | 0.23 | 0.1 | −2 | 65536 | 0 | – | – |
| jungle[4] sky_fog | 0x3 | 58/240 | 1,.977,.910 | 1.6 | 0 | 1500 | 20 | 0.02 | 0.02 | 0.6 | 0.2 | 0 | 65536 | 0 | – | – |
| jungle[5] sky_fog_night | 0x3 | 96/310 | – | 0.012 | 0 | 50 | 4.5 | 0.08 | 0.2 | 0 | 0.2 | 0 | 500000 | 0 | – | – |
| jungle[6] no_fog | 0x3 | 58/240 | – | 1 | 0 | 10 | 0.7 | 0.05 | 0.01 | 0.3 | 0.2 | −4 | 65536 | 0 | – | – |
| floodvoi[0] fog_outside | 0x7 | 80/240 | .408,.494,.294 | 0.5 | −5 | 150 | 2 | 2 | 1.5 | 0.4 | 0.6 | −2 | **50** | 10 | 5/5.5 | −0.2,−0.1,0.05 |
| floodvoi[1] fog_inside | 0x7 | 80/240 | same | 0.5 | −6 | 150 | 1.5 | 0.5 | 0.5 | 0.2 | 0.6 | −5 | **15** | 50 | 5/5.5 | same |
| floodvoi[3] fog_outside_lakebeds | 0x7 | 80/240 | .612,.659,.424 | 1 | −103 | 150 | 30 | 1.5 | 1.5 | 0.4 | 0.5 | −10 | 20 | 150 | 93/95 | same |
| floodvoi[4] voi_normal | 0x3 | 25/240 | .126,.126,.161 | 1 | −120 | 150 | 7 | 0.08 | 0.15 | 0.5 | 0.3 | −10 | 65536 | 0 | – | – |
| snowbound[0] | 0x3 | 75/70 | .302,.337,.663 | 3 | 0 | 30 | 10 | 0.07 | 0.05 | 0.4 | 0 | −20 | 65535 | 0 | – | – |

Scenario side `[tag]`:

| Scenario | `atmosphere` palette (name → setting index) | cluster data (`type` histogram per bsp) |
|---|---|---|
| `levels\multi\guardian\guardian` | empty | 1 bsp: all 25 = NONE ⇒ every cluster uses setting 0 |
| `levels\solo\010_jungle\010_jungle` | 0 misty_fog→0, 1 light_fog_and_haze→1, 2 light_haze→2, 3 fog_grunt_camp→3, 4 fog_night→5, 5 no_fog→6 | bsp_000 {0:7, 1:2, 5:2}; bsp_010 {1:14, 5:3}; bsp_015 {1:1, 2:7, 3:1}; bsp_020 {2:2, 3:8}; bsp_025 {2:13, 3:1}; bsp_030…060 all 2; bsp_intro all 4 |
| `levels\solo\050_floodvoi\050_floodvoi` | 0→0, 1→1, 2→2, 3 voi_normal→4, 4 fog_outside_lakebed→3, 5→5 | bsp_000…040 all 3 (voi_normal); bsp_050 {4:1, 5:1}; bsp_070 {1:1}; 055_bsp_000 all 3 |
| `levels\multi\snowbound\snowbound` | 0 snow→0 | all 42 = 0 |

Sky shaders choose their own setting (§3.4): jungle `sky\shaders\*`: 13 × `use custom setting` (index 4 `sky_fog` ×9, index 5 `sky_fog_night` ×4), 3 × `don't fog me`; guardian sky: all 6 flags 0 (default blended fog); floodvoi sky: 3 × `use custom setting` index 6 (`fog_sky`), 3 × `don't fog me`, 15 × flags 0. `[tag]`

Corpus facts (158 settings) `[tag]`: Flags 0x3 ×108, 0x7 ×40, 0x2 ×4, 0x0 ×3, 0xF ×2, **0x1 ×1** (only jungle[1] uses the real sun); `g` ≥ 0 everywhere (0…1); height scales can be 0 or negative (shrine `Hr = 0` with `Kr = 0`; isolation[0] `Hr = −10`).

---

### D.2 Selection and blending

#### D.2.1 Which setting a cluster has — `get_atmosphere_setting(cluster_ref)`
`[read]` `atmosphere.cpp:421-474`; dll `0x1801C4DE0`.

Returns NULL unless: `g_rasterizer_game_states->atmosphere_fog_enabled` **and** `bsp_index != NONE` **and** the bsp is active **and** the scenario's skya resolves. Then:

| Cluster `atmosphere index` | Result |
|---|---|
| NONE (−1) | `settings[0]` if the block is non-empty (debug name `"global_default"`), else NULL |
| `i` | `sbsp.atmosphere palette[i].Atmosphere Setting Index` = `k`; `settings[k]` if `k < count`, else NULL |

#### D.2.2 `compute_cluster_weights(starting_cluster, eye_point)`
`[read]` `atmosphere.cpp:528-631`; dll `0x1801C51C4`. Called once per player view at the top of `c_player_view::render` with the camera's cluster and `rasterizer_camera.position` (`render_player_view.cpp:1399-1402`; dll `0x180285378`), also by the texture-camera view (`render/views/render_texture_camera_view.cpp:272`).

Does nothing if `atmosphere_fog_enabled` is false or `scenario.atmospheric` is NONE. Otherwise it zeroes `m_weight`/`m_effect_weight` of every setting and:

**A. Fast path** — `game_is_multiplayer() && scenario.atmosphere.count <= 1`: the camera cluster's setting gets weight 1 (both weights). No blending.

**B. Blended path** (everything else):

1. `clusters = structure_clusters_in_sphere(start, eye, max(20, 3·R), 100)` — flood fill from the camera's cluster (plus its seam-connected twins in other bsps) through every cluster portal that the sphere touches (`sphere_intersects_cluster_portal_internal`); at most 100 clusters. `[read]` `structures/structures.cpp:188-301`
2. `d_i = structure_compute_cluster_distances(...)`: 0 for the camera's cluster, otherwise the smallest `structure_distance_to_portal(eye, portal)` over that cluster's own portals, minimised over seam-connected clusters. `[read]` `structures.cpp:391-495`
3. `w_i = compute_single_cluster_weight(d_i, F, P, R)` with R = `Cluster search radius`, F = `Falloff start distance`, P = `Distance falloff power`:
   `w = 1` if `R <= F`, else `w = clamp((R − d)/(R − F), 0, 1) ^ P`. `[read]` `atmosphere.cpp:1217-1239`
4. `total = Σ w_i` over **all** found clusters (including ones whose setting is NULL).
5. For each cluster with a non-NULL setting: `setting.m_weight += w_i / total`. Effect weight: if root flag `Lock Effects To Nearest Cluster` is set, `m_effect_weight = 1` only for the camera's own cluster, else `+= w_i / total`.

Consequences `[read]`:
- Weights live **per setting**, stored in the tag block element; several clusters sharing a setting add up.
- It is purely spatial and recomputed every frame from the camera position: **no smoothing over time**.
- Clusters with no setting still count in `total`, so the blended result is scaled toward zero next to them (all fields in §2.3 are scaled, including the height scales and `max_fog_thickness`).

#### D.2.3 `populate_atmosphere_parameters` → `s_weighted_atmosphere_parameters`
`[read]` `atmosphere.cpp:750-763` (dll `0x1801C5534`), `accumulate_atmosphere_settings` `atmosphere.cpp:476-526` (dll `0x1801C4F44`), struct `sky_atm/atmosphere.h:22-42` (124 bytes).

The caller zero-fills the struct (`atmosphere_enabled = false`, rest memset 0; `render_player_view.cpp:1436-1439`), then for **every** setting `s` of the skya with weight `w = s.m_weight`: if `s.Flags` bit0 (`Enable Atmosphere`) is set, add `w × field`:

| Off | Field | Accumulated from |
|---|---|---|
| 0x00 | `bool atmosphere_enabled` | set true if any enabled setting has `w > 0` |
| 0x04 | `sun_intensity` rgb | `w ×` sun colour from `get_sun_parameters` (§3.2) |
| 0x10 | `sun_direction` | `w ×` sun direction (normalised later) |
| 0x1C | `distance_bias` | `Distance Bias` |
| 0x20 | `max_fog_thickness` | `Max Fog Thickness` |
| 0x24 | `beta_m` | `beta_m` (runtime) |
| 0x30 | `beta_p` | `beta_p` (runtime) |
| 0x3C | `beta_m_angular` | `beta_m_theta_prefix` |
| 0x48 | `beta_p_angular` | `beta_p_theta_prefix` |
| 0x54 | `heyey_greenstein` | `Sun Phase Function` |
| 0x58 | `reference_datum_plane` | `Sea Level` |
| 0x5C | `mie_height` | `Mie Height Scale` |
| 0x60 | `rayleigh_height` | `Rayleign Height Scale` |
| 0x64 | `patchy_fog_density` | `Sheet density` — only if `Flags` bit2 (`Patchy Fog`) |
| 0x68 | `full_intensity_height` | same condition |
| 0x6C | `half_intensity_height` | same condition |
| 0x70 | `wind_direction` | same condition |

Everything is a plain linear weighted sum (the β vectors, `g`, heights, even the sun direction). The result is copied to `m_default_parameters`, `m_last_custom_index = −2` (`_default_atmosphere_index`), and `set_constant(&m_default_parameters, vs = true)` uploads it. `[read]` `atmosphere.inl:59-66`, `render_player_view.cpp:1436-1442`; dll `0x180285378`.

#### D.2.4 Edge cases

| Case | What happens | Source |
|---|---|---|
| Cluster `atmosphere index` NONE | uses `settings[0]` | §2.1 `[read]` |
| Palette entry points past the settings block | NULL: no contribution, but its `w` still dilutes `total` | `[read]` `atmosphere.cpp:449`, `:582-586` |
| Setting has `Enable Atmosphere` off | contributes nothing; if no enabled setting has weight > 0, `atmosphere_enabled` stays false | `[read]` `atmosphere.cpp:480-485` |
| Scenario has no skya | no weights; `get_global_atmosphere_parameters()` returns NULL; struct stays zero ⇒ `set_constant` calls `disable_atmosphere()` | `[read]` `atmosphere.cpp:735-748, 771-774` |
| `atmosphere_fog_enabled` false (HS `render_atmosphere_fog`) | `get_atmosphere_setting`/`get_global…` return NULL, `set_constant` ⇒ `disable_atmosphere()`; patchy fog and weather occlusion are skipped; weather effects are hidden (`effect_should_render`, `effects/effects.cpp:2323`) | `[read]` |
| `disable_atmosphere()` | writes **only** `v_atmosphere_constant_1 = (−1,−1,−1,−1)` and sets `m_last_custom_index = −3`; the shader's `ATMOSPHERE_ENABLE < 0` branch returns `extinction = 1, inscatter = 0` | `[read]` `atmosphere.cpp:336-351`, dll `0x1801C49DC`; `atmosphere_fx:37-41` |
| Game-state defaults | `atmosphere_fog_enabled = patchy_fog_enabled = weather_enabled = true`, reset on every map load | `[read]` `rasterizer/rasterizer_main.cpp:510-514, 615-620`; struct `rasterizer/rasterizer.h:126-134` |

---

### D.3 Constant computation

#### D.3.1 The runtime β vectors — `precompute_scattering_coefficients(setting)`
`[read]` Ares `atmosphere.cpp:889-980` (tables `:205-331`); x360 `0x82903380` — every literal and the call sequence match (1000, 6.5785231e-17, 2.545e25, 1.06, 300/800/5, 1e-9, 8π³ = 248.0502, 3, 4, 3.9, 0.434π = 1.36345, 2π, 0.01, 2π² = 19.7392, 0.7629, 0.217, 650/570/475; 3+4 `c_spectral_curve` ctors, 4 `set`, 3+12 `get_value`, 4 `powf`).

**Who calls it:** nobody in either cache build (x360: only a table reference). In the current dll the function is **gone**: a byte search of the whole image for the floats 2.545e25, 6.5785231e-17 and 0.7629 finds none (the same search finds 0.693147 and 1.442695), and the atmosphere functions sit contiguously at `0x1801C45CC…0x1801C5A20` with none larger than 1,037 bytes (the x360 body is 3,740 bytes). So the game expects the four vectors baked into the tag by the tools (`c_sky_atm_parameters::postprocess`, declared `sky_atm_definitions.h:80`, body not in Ares). `[read]` for the absence, `[inferred]` for "tool calls exactly this function".

Per wavelength λ (nm) from 300 to 800 step 5 (101 samples), λ_m = λ·1e−9, `N = 2.545e25`, `anis = 1.06`, `c = 6.5785231e-17`, `V = 4`:

| Quantity | Formula |
|---|---|
| `b_m` (Rayleigh total) | `8π³ · n2_1(λ) · 1.06 / (3 · N · λ_m⁴)` |
| `b_p` (Mie total) | `0.434 · π · c · (2π/λ_m)^(V−2) · K(λ) · 0.01^(V−3)` |
| `b_m_ang_prefix` | `2π² · n2_1(λ) · 1.06 · 0.7629 / (3 · N · λ_m⁴)` |
| `b_p_ang_prefix` | `0.434 · 0.5 · c · (2π/λ_m)^(V−2) · 0.01^(V−3)` |

`n2_1(λ)` = `k_n2_1Amplitudes` (51 points, 300–800 nm), `K(λ)` = `k_spectrum` (501 points; the `k_25_spectrum` branch is dead because `V > 3.9`). Curves are `c_spectral_curve` (`sky_atm/sky_math.cpp:108-223`): Catmull-Rom between interior control points, linear in the first/last interval, clamped outside.

Then for **R = 650 nm, G = 570 nm, B = 475 nm**: `beta_x.{i,j,k} = curve(λ) × multiplier × 1000`, with `Rayleigh Multiplier` for the two `_m` vectors and `Mie Multiplier` for the two `_p` vectors (`k_scattering_scale_factor = 1000`). If `De-saturation > 0`, each of the four vectors becomes `v·(1 − s) + mean(v)·s`.

**Units:** distances are raw world units everywhere; there is no metres conversion. The ×1000 is the only scale. `[read]`

Reference numbers from a Python port of the Ares function (`r1-h3/d/atm.py`; double arithmetic, **not checked against a built map**, §9.2), multipliers = 1, no desaturation:

| | R (650) | G (570) | B (475) |
|---|---|---|---|
| `beta_m` | 0.00589321 | 0.0100485 | 0.0211721 |
| `beta_p` | 0.0573728 | 0.0739789 | 0.105115 |
| `beta_m_theta_prefix` | 0.000357774 | 0.000610042 | 0.00128535 |
| `beta_p_theta_prefix` | 0.0133389 | 0.017346 | 0.0249782 |

#### D.3.2 Sun — `get_sun_parameters(camera_cluster, setting)`
`[read]` `atmosphere.cpp:389-419` (dll `0x1801C4B6C`), `get_sun_constants_from_sky` `:353-387` (dll `0x1801C4A24`), colour maths `sky_atm/sky_math.inl:22-93`.

| Setting flag | Sun intensity | Sun direction |
|---|---|---|
| `Override Real Sun Values` set (154 of 158 kit settings; the only enabled setting without it is jungle[1]) | `Color` → CIE XYZ → xyY, replace Y by `Intensity`, back to RGB (matrices below) | `(sin θ cos φ, sin θ sin φ, cos θ)`, θ = `Pitch`·π/180, φ = `Heading`·π/180 |
| clear, camera cluster has a bsp | `scenario.structure bsps[camera bsp].default sky` → `skies[i].sky` (scenery) → model → render_model → **last** element of `sky lights`: `intensity × solid angle × 0.2` | that element's `direction` |
| clear, sky index out of range / missing tags / no sky lights | `(1,1,1)` | `global_down3d` = (0,0,−1) |
| clear, camera cluster bsp NONE | outputs are left uninitialised (Ares locals; edge case) | – |

RGB→XYZ: `X = .412424R + .357579G + .180464B; Y = .212656R + .715158G + .0721856B; Z = .0193324R + .119193G + .950444B`. XYZ→RGB: `R = 3.240479X − 1.53715Y − .498535Z; G = −.969256X + 1.875991Y + .041556Z; B = .055648X − .204043Y + 1.057311Z`. xyY: `x = X/(X+Y+Z)`, `y = Y/(X+Y+Z)` (0 if the sum is 0); back: `X = x·Y/y`, `Z = (1−x−y)·Y/y` (all 0 if `y == 0`).

Direction convention: SUN_DIR points **from the scene toward the sun**. `[tag]` jungle sky render_model `levels\solo\010_jungle\sky\sky` `sky lights[199]` = direction (−0.4145, −0.7180, 0.5592), intensity (105243, 99885, 91238), solid angle 4.398e−5 — azimuth 240°, 56° from zenith, matching the override values authored on the same level (Heading 240, Pitch 58). So `Pitch` is the angle from straight up. Real-sun intensity for jungle[1]: (0.9258, 0.8786, 0.8026). `[tag]`+arithmetic.
Note: the sun used is the sky of the **camera's** bsp, for every setting being blended. `[read]`

#### D.3.3 The seven constants — `set_constant(parameters, vs)`
`[read]` `atmosphere.cpp:765-846`; dll `0x1801C55C0` (identical formulas; ids 2686976/2686982 for VS, 4128773/4128779 for the patchy-fog PS). HLSL names `atmosphere_fx:13-27`; registers `hlsl_constant_persist_h:46-55` (DX9/Xenon numbering) and `hlsl_constant_persist_fx:46-54` (DX11 cbuffer `AtmosphereVS`, buffer slot 41).

If `parameters == NULL`, or `atmosphere_fog_enabled` is false, or `!parameters->atmosphere_enabled` ⇒ `disable_atmosphere()`. Otherwise, with `P` = the weighted struct, `L = 1.4426950` (log2 e), `g = P.heyey_greenstein`:

| HLSL constant | Reg (DX9) | HLSL macro | Value |
|---|---|---|---|
| `v_atmosphere_constant_0.xyz` | c233 | `SUN_DIR` | `normalize(P.sun_direction)`, default (0,0,−1) if degenerate |
| `v_atmosphere_constant_0.w` | | `DIST_BIAS` | `P.distance_bias` |
| `v_atmosphere_constant_1.xyz` | c234 | `SUN_INTENSITY_OVER_TR_PLUS_TM` | `P.sun_intensity / (P.beta_m + P.beta_p)` per channel if **all three** sums > 0.0001, else (0,0,0) |
| `v_atmosphere_constant_1.w` | | `ATMOSPHERE_ENABLE` = `MAX_FOG_THICKNESS` | `max(0.1, P.max_fog_thickness)`; −1 when disabled |
| `v_atmosphere_constant_2.xyz` | c235 | `TOTAL_RAYLEIGH_LOG2E` | `P.beta_m × L` |
| `v_atmosphere_constant_2.w` | | `HEYEY_GREENSTEIN_CONSTANT_PLUS_ONE` | `g + 1` |
| `v_atmosphere_constant_3.xyz` | c236 | `TOTAL_MIE_LOG2E` | `P.beta_p × L` |
| `v_atmosphere_constant_3.w` | | `REFERENCE_DATUM_PLANE` | `P.reference_datum_plane` |
| `v_atmosphere_constant_4.xyz` | c237 | `RAYLEIGH_THETA_PREFIX` | `P.beta_m_angular` |
| `v_atmosphere_constant_4.w` | | `REFERENCE_MIE_HEIGHT_SCALE` | `P.mie_height` |
| `v_atmosphere_constant_5.xyz` | c238 | `MIE_THETA_PREFIX_HGC` | `(1 − g²) × P.beta_p_angular` |
| `v_atmosphere_constant_5.w` | | `REFERENCE_RAY_HEIGHT_SCALE` | `P.rayleigh_height` |
| `v_atmosphere_constant_extra.xyzw` | c15 | `.x` = `HEYEY_GREENSTEIN_CONSTANT_TIMES_TWO` | `2g` in all four |

No clamp on heights or `g` here. `vs = false` writes the same seven vectors to the patchy-fog PS block instead (`atmosphere_constant_0..5`, `_extra`).

Example vectors from the port (§9.2 applies), with override suns:

| | guardian[0] | jungle[2] light_haze |
|---|---|---|
| c0 | 0.71797, 0.41452, 0.55919, −20 | −0.42402, −0.73443, 0.52992, −4 |
| c1 | 1.27203, 5.88722, 4.37945, 65535 | 249.782, 188.183, 109.354, 65536 |
| c2 | 0.00142784 ×3, 1.75 | 0.00155569, 0.00227507, 0.00420082, 1.3 |
| c3 | 0.284291 ×3, −10 | 0.00444802, 0.00540632, 0.0072031, 0 |
| c4 | 6.00844e−5 ×3, 25 | 6.54646e−5, 9.57367e−5, 1.76773e−4, 0.7 |
| c5 | 0.0202938 ×3, 100 | 6.54382e−4, 8.00237e−4, 0.00107805, 10 |
| extra | 1.5 | 0.6 |

#### D.3.4 Per-draw overrides
`[read]` `render_method_submit_volatile_per_shader`, `render_method_submit.cpp:1816-1834`; dll `0x18028A3F0`; flags `render_methods/render_method_definitions.h:391-397`; `[tag]` `render_method.json`.

For every render-method draw that is **not** implicit geometry and whose entry point is **not** `albedo` (1) or `shadow_generate` (10):

| `render_method.shader flags*` | Action |
|---|---|
| bit1 `use custom setting` (tested first) | `set_atmosphere_constants_by_index(render_method.Custom fog setting index)`: takes `skya.atmosphere settings[index]` **alone at weight 1** (through the same accumulate/`set_constant`, sun from the camera's bsp sky if not overridden); index out of range or no skya ⇒ `disable_atmosphere()` |
| bit0 `don't fog me` | `disable_atmosphere()` |
| neither | `restore_default_atmosphere_constants()` (re-upload the view's blended set if something else was last set) |

`m_last_custom_index` caches the last upload: `≥ 0` custom index, −1 invalid, −2 default, −3 disabled. `[read]` `atmosphere.h:74-79`.

- **Sky**: the sky is ordinary scenery drawn with ordinary render methods (`render/render_sky.cpp` holds no draw code); it gets "different constants" only through these two flags. Kit sweep of `levels\**` render methods with any shader flag set: 471 (248 `use custom setting`, 189 `don't fog me`, 6 both, 28 with `calculate Z camera`); of those, in paths containing `sky`: 247 `use custom setting`, 166 `don't fog me`, 6 both. `[tag]` A sky shader with neither flag is fogged with the camera's blended set like any geometry (guardian).
- **First person**: no atmosphere call in `render_first_person` (grep of Ares for `atmosphere` lists every call site: player view, texture camera view, render-method submit, lightmap shadows, particles/beams/contrails/light volumes, patchy fog, water). FP geometry uses whatever its render methods' flags select. `[read]`
- **Per object**: there is no per-object atmosphere; the blend is computed at the camera once per view. `[read]`
- Effects restore the default set when their definition is fogged: particles (`gpu_particle/particle_block.cpp:962-966`), beams (`beam_gpu.cpp:622-625`), light volumes (`light_volume_gpu.cpp:593`), contrails (`contrail_gpu.cpp:792`). Lightmap shadows restore it too (`render/render_lightmap_shadows.cpp:666, 1044`). `[read]`
- `sampler_atmosphere_neta_table` (VS sampler 0 in `hlsl_constant_persist_fx:132`) is never sampled by any kit HLSL file and never bound in Ares (`get_atmosphere_texture_ref` is declared only). Dead. `[read]` (grep of 373 HLSL files and Ares.)

---

### D.4 Shader side

#### D.4.1 `compute_scattering(view_point, world_scene_point, out extinction, out inscatter)`
`[read]` `atmosphere_fx:31-107`. Per RGB channel; `S` = SUN_DIR, `E` = eye, `P` = vertex world position.

```
if c1.w < 0:  extinction = 1, inscatter = 0
v      = E − P;  d = |v|
cosθ   = −dot(v/d, S)                 // cosine between the eye→vertex ray and the sun direction
d'     = min(max(d + DIST_BIAS, 0), MAX_FOG_THICKNESS)
h_e    = max(E.z − SEA, 0);  h_p = max(P.z − SEA, 0);  Δ = h_e − h_p
if Δ² > 0.001:
    s_M = −(exp(−h_e/H_M) − exp(−h_p/H_M)) · d' · H_M / Δ      // "dp" in the source
    s_R = −(exp(−h_e/H_R) − exp(−h_p/H_R)) · d' · H_R / Δ      // "dm"
else:
    s_M = exp(−h_e/H_M) · d';   s_R = exp(−h_e/H_R) · d'
extinction = exp(−(β_R · s_R + β_M · s_M))
inscatter  = [E_sun/(β_R+β_M)] · [β_Rθ · (1 + cos²θ) + (1−g²) · β_Mθ · (1 + g − 2g·cosθ)^(−1.5)] · (1 − extinction)
```

The source writes the exponentials as `exp2(x · log2e)` (heights pre-multiplied by `k_log2_e`, βs pre-multiplied on the CPU). The Mie term uses `(1 + g)`, not `(1 + g²)`; the CPU twin `c_atmosphere_fog_interface::compute_scattering` does the same (`atmosphere.cpp:1176-1177`). Translation hazards: `H = 0` or negative height scales reach the divisions unguarded (shrine, isolation, and any blend diluted toward 0, §2.2).

#### D.4.2 Where it is evaluated
Every call to `compute_scattering` in the kit HLSL (373 files scanned for `compute_scattering|extinction|inscatter|atmosphere`; each call mapped to its enclosing function) sits in a **vertex-stage** function. The constants exist only in the VS block. The single pixel-stage consumer of atmosphere constants is the patchy fog shader (own PS copies). `[read]`

| File | Functions calling it |
|---|---|
| `entry_points_fx` (shader, halogram, custom via `#include`) | `static_per_pixel_vs:463`, `static_sh_vs:572`, `static_per_vertex_vs:718`, `static_per_vertex_color_vs:826`, `static_prt_ambient_vs:982`, `static_prt_linear_vs:1050`, `static_prt_quadratic_vs:1149` |
| `terrain_fx` | `static_per_pixel_vs:903`, `static_per_vertex_vs:1252`, `static_sh_vs:1304`, `dynamic_light_vs:1366` |
| `foliage_fx` | `static_common_vs:258`, `static_per_vertex_vs:419` |
| `glass_fx`, `skin_fx`, `cortana_fx` | their static `_vs` functions |
| `decorators_hlsl` | `default_vs:292` |
| `water_shading_fx` | `transform_vertex:491` |
| `particle_render_hlsl`, `beam_fx`, `contrail_render_hlsl`, `light_volume_fx` | `default_vs` |
| `alpha_test_explicit_hlsl`, `shadow_generate_fx` (`shadow_apply_vs`) | `default_vs` / `shadow_apply_vs` |

#### D.4.3 How each entry point applies it

`shader` family (`entry_points_fx`; `BLEND_FOG_INSCATTER_SCALE` from `blend_fx`):

| Entry point | Scattering | Application (`[read]` line) |
|---|---|---|
| `albedo` (1), `static_default` (2) | none | writes albedo/normal only (`:63-161`); engine does not even touch the constants for albedo |
| `static_per_pixel` (3) | per vertex → COLOR0/COLOR1 | `out = (lit · extinction + inscatter · SCALE) · g_exposure.r` (shared output functions, `:261/:266` and `:403/:408`) |
| `static_per_vertex` (4) | per vertex; inscatter packed in `texcoord.zw` + `extinction.w` (`:717-720`) | same (`:403/:408`) |
| `static_sh` (5) | per vertex | same (`:261/:266`) |
| `static_prt_ambient/linear/quadratic` (6–8) | per vertex | same (`:261/:266`) |
| `static_per_vertex_color` (13) | per vertex | `((vert_color + simple_lights) · albedo + self_illum) · extinction + inscatter · SCALE`, `× g_exposure.r` (`:889-890`) |
| `dynamic_light` (9), `dynamic_light_cinematic` (15) | **none** (VS does not call it) | `radiance · g_exposure.r · unshadowed` — additive light is **not** attenuated (`:1399`, `default_dynamic_light_ps`; VS `:1223` has no scattering call) |
| `lightmap_debug_mode` (14) | none | – |

`lit` = `diffuse·albedo + specular + self_illum + envmap` (after `APPLY_OVERLAYS`). Blend-mode variants (`blend_fx:22-67`):

| `blend_mode` | `BLEND_FOG_INSCATTER_SCALE` | Note |
|---|---|---|
| opaque, alpha_blend, pre_multiplied_alpha | 1.0 | full formula |
| additive | 0.0 | extinction only |
| multiply, double_multiply | – | `BLEND_MULTIPLICATIVE` path: **no lighting, no fog, no exposure** (`entry_points_fx:253-257, :395-399, :886-887`) |

Other families `[read]`:

| Family | Rule |
|---|---|
| terrain (`terrain_fx`) | static: `(lit · extinction + inscatter) · g_exposure.r` (`:1190`). **dynamic_light**: `(light · extinction) · g_exposure.r`, comment "don't need inscatter because that has been added already in static lighting pass" (`:1504`) — terrain attenuates dynamic lights, `shader` does not |
| foliage (`foliage_fx`) | `(lighting · albedo · extinction + inscatter · SCALE) · g_exposure.r` (`:280`) |
| decorators (`decorators_hlsl`) | VS: `ambient_light.rgb *= extinction`, `inscatter` passed; PS: `color = albedo · light + inscatter; color.rgb *= g_exposure.r` (`:291-299, :347-353`) |
| water (`water_shading_fx`) | VS at the displaced vertex (`:488-491`); PS: `out = (out − bed·k) · extinction + inscatter · SCALE · (1 − k)`, `× g_exposure.r`, then the refracted bed (already fogged scene colour) is added back (`:1028-1036`) |
| particles (`particle_render_hlsl`) | only with category option `fog = on`: `color *= extinction; color_add += inscatter · v_exposure.x` (`:673-679`); engine restores the default set when `get_particle_fogged()` |
| beams / contrails / light volumes | `m_color *= extinction; m_color_add = inscatter · v_exposure.x` when fogged (`beam_fx:249-252`, `contrail_render_hlsl:304-307`, `light_volume_fx:155-158`) |
| cortana | `(lit · extinction + inscatter · SCALE) · g_alt_exposure.g · 2` (`cortana_fx:234`) |
| decals (`decal_fx`) | no atmosphere reference (grep) |
| sky | normal render methods + §3.4 flags. `sky_dome_simple_hlsl` (explicit shader, `//@generate sky`) has no atmosphere: `vertex colour · g_exposure.r + sun lobe` from `p_lighting_constant_0/1` (`:43-52`) |
| lightmap shadow apply (`shadow_apply_hlsl`) | screen pass that darkens the scene; to keep fog correct it re-adds `inscatter·(1−darken)` with a **linear-in-depth** inscatter: `inscatter = −depth · p_lighting_constant_3 + p_lighting_constant_4` (`:211-217`). The two constants come from the CPU `compute_scattering` evaluated at the shadow volume's near and far side (`render/render_lightmap_shadows.cpp:739-772`) |

#### D.4.4 Is there a full-screen fog pass?
No atmosphere pass. Checked: (a) the pass order in `c_player_view::render` (`render_player_view.cpp:1386-1570`): albedo → SSAO → static lighting → lightmap shadows → dynamic lights → first person → water → `queue_patchy_fog` → transparents → distortions → lens flares → weather occlusion → postprocess; (b) grep of all Ares source for `fog`/`atmosphere`: the only screen-space fog draws are `c_patchy_fog::render_patchy_fog` (§5) and `c_water_renderer::render_underwater_fog` (§6); (c) no postprocess HLSL references the atmosphere constants. `[read]`

---

### D.5 Patchy fog

#### D.5.1 When
`[read]` `render_player_view.cpp:1513-1516, 936-969`; dll `0x180285378` (tests game-state byte `+2`), `0x18028431C`.

- `c_patchy_fog::frame_advance_all(game_dt)` each frame stores `ms_dt` (`main/main_render.cpp:841`, `render_patchy_fog.cpp:131-137`).
- In `c_player_view::render`, after water and before `render_transparents()`: `if (game_states->patchy_fog_enabled) queue_patchy_fog()`.
- `queue_patchy_fog`: needs a render camera and `get_global_atmosphere_parameters() != NULL`. Adds **one transparent element**: centroid = `camera.position + camera.forward × Transparent sort distance`, plane normal = `−forward` through that point, sort layer = `Transparent sort layer` (0 `invalid` ⇒ `normal`), last argument (radius) = sort distance, callback `render_patchy_fog_callback`.
- The callback draws only if (`render_patchy_fog.cpp:221-224`; dll thresholds confirmed): `atmosphere_fog_enabled` **and** `m_default_parameters.atmosphere_enabled` **and** `skya.Fog Bitmap != NONE` **and** blended `patchy_fog_density > 0.001`. The density is non-zero only from settings with `Flags` bit2 `Patchy Fog` (§2.3).

#### D.5.2 State and geometry
`[read]` `set_rasterizer_state`, `render_patchy_fog.cpp:154-171`; blend table `rasterizer/rasterizer_states.cpp:447-455`.

| Item | Value |
|---|---|
| Shader | explicit `c_rasterizer_globals::_shader_patchy_fog` (56), vertex type `patchy_fog`, entry point `default`; kit source `patchy_fog_hlsl`, tags `rasterizer\shaders\patchy_fog.{vertex,pixel}_shader` |
| Blend | `_alpha_blend_multiply_add`: `dst = src.rgb + dst · (1 − src.a)` (colour and alpha) |
| Depth | read (test, no write); stencil off |
| Sampler 0 | `Fog Bitmap` bitmap 0, wrap, bilinear (`tex_noise`) |
| Sampler 1 | `_surface_depth_stencil`, clamp, point (`tex_scene_depth`) |
| Target | the accumulation targets already bound for transparents |
| Geometry | **one quad** (`draw_primitive_up`, quad list, 1 prim): the four NDC corners at the depth of view-space z = −1, un-projected with `inverse(view × projection)`; texcoord = the NDC corner (±1, ±1). VS: `position = mul(pos, View_Projection)`, `world_space = pos/pos.w`, `texcoord.z = position.w` (`patchy_fog_hlsl:33-55`) |
| Sheets | **8**, all summed in the pixel shader (`static num_sheets_to_draw = 8`, `:339`); not separate geometry |

#### D.5.3 CPU state per view (`c_patchy_fog`, one per player view)
`[read]` `render_patchy_fog.cpp:226-292`, header `render/render_patchy_fog.h:40-48`.

- Camera delta since last frame: `movement` (eye displacement) and Euler deltas of the new basis in the old basis; `d_theta = −yaw`, `d_phi = −roll`, `m_roll −= pitch`.
- `net_fog_movement = movement − wind_direction × ms_dt`; split into `forward_motion`, `upward_motion`, `rightward_motion` (right = forward × up).
- `m_distance_to_first_sheet −= forward_motion`; kept in `[near_z, near_z + s]` (s = `Distance between sheets`) by adding/removing whole sheets, which also steps `m_starting_sheet_attribute_index` modulo 100.
- `m_closest_fog_z` is 0 forever (only the constructor writes it — grep of Ares), so `first_sheet_to_draw = 0` and `fade_z = near_z`.
- `nearest_fade = min((m_distance_to_first_sheet − near_z)/s, 1)`, `furthest_fade = 1 − nearest_fade`.
- Per sheet `i` (0..7): `attr = (m_starting_sheet_attribute_index + i) % 100`; `depth_i = i·s + m_distance_to_first_sheet`; `scale = depth_i / s`;
  `m_lateral_offsets[attr] += (rightward/s)·basis.x + (upward/s)·basis.z + scale·d_theta·basis.x + scale·d_phi·basis.z`;
  `m_vertical_offsets[attr] += (rightward/s)·basis.y + (upward/s)·basis.w + scale·d_theta·basis.y + scale·d_phi·basis.w`.

For a static camera only the wind term moves the noise: sheets drift toward/sideways at `Wind direction` world units per second.

#### D.5.4 Constants
`[read]` `render_patchy_fog.cpp:294-412`; HLSL `patchy_fog_registers_fx:57-85`, `patchy_fog_registers_h:10-33`; ids confirmed in dll (4128768–4128772, 4194304–4194307, +4…+11).

| HLSL constant (PS) | DX9 reg | Value |
|---|---|---|
| `inverse_z_transform` | c32 | `(Pinv[2][2], Pinv[2][3], Pinv[3][2], Pinv[3][3])`, Pinv = inverse projection; shader: `t = xy·depth + zw; view_z = t.x / −t.y` |
| `texcoord_basis` | c33 | `(cos r, sin r, −sin r, cos r)`, r = `m_roll` |
| `attenuation_data` | c34 | `x = full_intensity_height + reference_datum_plane`; `y = 10000` if half == full else `0.693147/(half − full)`; `z = Depth fade factor`; `w = Distance between sheets` |
| `eye_position` | c35 | `(eye, 1)` |
| `window_pixel_bounds` | c36 | `x = (x0+x1+1)·0.5/screen.x1`, `y = (y0+y1+1)·0.5/screen.y1`, `z = (x1−x0)·0.5/screen.x1`, `w = (y1−y0)·(−0.5)/screen.y1` (window and screen bounds are the same rectangle here) |
| `atmosphere_constant_0..5`, `_extra` | c215–c221 | same seven vectors as §3.3 from `m_default_parameters` (`set_constant(..., vs = false)`) |
| `sheet_fade_factors0/1` | c40, c41 | `density × (nearest_fade, 1, 1, 1)` and `density × (1, 1, 1, furthest_fade)` |
| `sheet_depths0/1` | c42, c43 | `m_distance_to_first_sheet + i·s`, i = 0..3 and 4..7 |
| `tex_coord_transform0..7` | c44–c51 | `xy = centre`, `zw = half extents`: `half_x = (repeat/2π)·half_fov_x·scale`, `half_y = (repeat/2π)·half_fov_y·scale` (`half_fov = atan(1/proj[0][0])`, `atan(1/proj[1][1])`); `centre = (lateral, vertical)[attr]·(repeat/2π) + off-centre term (proj[2][0], proj[2][1]; 0 for a symmetric frustum) + hash offset`; hash: `t = (attr·77) % 100`, offset = `((t % 10)/10, (t / 10)/10)` |

`repeat` = `Texture repeat rate`.

#### D.5.5 Pixel shader
`[read]` `patchy_fog_hlsl:91-226`.

```
uv_screen   = window_pixel_bounds.xy + ndc.xy · window_pixel_bounds.zw
scene_z     = view-space depth from tex_scene_depth
fade_i      = clamp(1 − exp(−(scene_z − depth_i) · depth_fade), 0, 1) · sheet_fade_i          // 8 sheets
noise_i     = tex_noise(centre_i + ndc.x · half_x_i · basis.xy + ndc.y · half_y_i · basis.zw).x ^ 2
height_i    = view_dir.z · depth_i + eye.z            // view_dir = normalize(world_space − eye)
fade_i     *= min(1, exp(attenuation.y · (attenuation.x − height_i)))
optical     = Σ fade_i · noise_i
opacity     = 1 − exp(−β_M.x · optical)              // red channel of TOTAL_MIE only
cosθ        = dot(view_dir, SUN_DIR)
inscatter   = c1.xyz · c5.xyz · (c2.w − extra.x · cosθ)^(−1.5) · opacity
inscatter  *= smoothstep(0.03, 0.3, scene_z − quad_view_depth)       // quad_view_depth = 1
out         = (inscatter · g_exposure.r, opacity)
```

Notes: the shader's comment calls `c1.xyz` "SUN_INTENSITY / TOTAL_MIE", but the engine uploads `sun / (β_R + β_M)` (§3.3). Only the Mie phase term is used; Rayleigh does not colour patchy fog. The result composites as `dst = inscatter + dst·(1 − opacity)`.

#### D.5.6 Enables, summary
`skya.Fog Bitmap` set; at least one weighted setting with `Flags` = Enable + Patchy Fog and `Sheet density` > 0; `patchy_fog_enabled` (HS `render_patchy_fog`, default true) and `atmosphere_fog_enabled` true. Kit: 29 of 44 skya have a fog bitmap; 42 of 158 settings have the Patchy Fog flag. `[tag]`

---

### D.6 Planar fog and other fog

| Thing | State | Evidence |
|---|---|---|
| `planar_fog` (`fog `) and `patchy_fog` (`fpch`) tag groups | **dead**. Definitions exist (`definitions/halo3_mcc/planar_fog.json`, `patchy_fog.json`), but no other group's JSON allows a reference to either (text search of every definition file for `"fog "`/`"fpch"`: only those two files), and the kit has no such tag (`find ~/Halo/halo3_mcc/tags -name "*.planar_fog" -o -name "*.patchy_fog"`: none) | `[tag]` |
| `s_planar_fog_definition`, `s_scenario_patchy_fog` | struct declarations only, no code uses them | `[read]` `scenario/fog_definitions.h:20-41`, `scenario_definitions.h:583-593`; grep `fog` over Ares |
| `scenario/scenario_fog.h` | empty header | `[read]` |
| `structure_bsp_cluster_has_planar_fog` | stub, returns false | `[read]` `structures/structure_bsp_definitions.cpp:389-397` |
| sbsp `fog planes*` / `fog zones*` | debug-info blocks only (debug line drawing) | `[read]` `structure_bsp_definitions.h:303-342`; `[tag]` `scenario_structure_bsp.json` |
| `render_fog_enabled` global | defined, never read | `[read]` `render/render.cpp:303` |
| Scenario "fog palette" | none; the only palettes are `weather palette`, `atmosphere`, `camera fx palette` | `[tag]` `scenario.json` |
| **Underwater fog** | live, full-screen. When `scenario_position_underwater(camera)` is true the water pass draws a 4-vertex strip with the `water_ripple` explicit shader (`shadow_apply` entry) reading `_surface_post_LDR` + depth, constants `k_ps_water_underwater_murkiness` and `k_ps_water_underwater_fog_color`. Values: defaults 0.8 and (0.1, 0.2, 0.12), replaced by the `skya.underwater settings` element whose `Name` equals the water volume's name | `[read]` `render/render_water.cpp:265-268, 615-637, 957-981`; `render_player_view.cpp:1005` |
| Weather (`weather palette`, skya `Weather effect`) | particle effects, not fog. `change_pvs` creates one weather effect per active setting (single-screen only); particle LOD uses `get_cluster_weight_for_effects` | `[read]` `atmosphere.cpp:1001-1131`; `effects/particle_location.cpp:316` |

---

### D.7 Weather occlusion

`c_player_view::render_weather_occlusion()` runs last in the frame, before postprocess, only if `atmosphere_fog_enabled` and `effects_get_weather_occlusion_obb` returns a box. The box is created when a weather particle system updates (`effect_update_weather_occlusion`): forward = world down, half-height `g_max_weather_occlusion_height × 0.5` (default 20 ⇒ 10 units), half-width `max(previous, lod_out_distance × 1.5)`, re-centred on the camera each frame. `c_occlusion_view::render` then computes structure-only visibility (objects ignored), sets up a shadow-style camera at `k_shadow_resolution`, and draws `c_structure_renderer::render_occlusions()` — a **top-down depth map of the level geometry around the camera** — into the shadow depth surface (`_surface_shadow_1`). Readers: the GPU particle update shader (`particle_update_hlsl:94-112`, `sampler_weather_occlusion`, compute sampler 1) and `particle_render_hlsl:388`, which transform a particle by `world_to_occlusion` and kill/hide it when it is below the stored depth, so rain and snow stop under roofs. `c_render_globals::m_weather_occlusion_available` tells the particle code whether the map is valid. Nothing in the world entry points reads it. `[read]` `render_player_view.cpp:1057-1082, 1555`; `render/render_occlusions.cpp:73-131`; `effects/effects.cpp:784, 2910-2927, 2995-3009`; `gpu_particle/particle_block.cpp:807-811`. A static world previewer can skip it.

---

### D.8 What a previewer must supply (static view, camera in one cluster)

1. **Resolve the setting(s).** `scenario.atmospheric` → skya. Camera cluster → setting via the scenario path in §1.3 (loose sbsp fields are empty); NONE ⇒ `settings[0]`. For a faithful single-cluster view use that setting at weight 1 (exact for multiplayer scenarios with ≤ 1 palette entry; for others it is exact only while no other cluster is within the falloff, §2.2). Full fidelity needs §2.2 (portal flood fill + portal distances).
2. **Compute the four β vectors** per setting with §3.1 (tables `k_spectrum`, `k_n2_1Amplitudes` from Ares `atmosphere.cpp:258-327`); loose tags hold zeros.
3. **Sun** per §3.2 (override flag ⇒ xyY recolour + spherical direction; otherwise last `sky lights` element of the camera bsp's default sky × solid angle × 0.2).
4. **Blend** (if more than one setting) per §2.3, then **seven VS vectors** per §3.3 into `v_atmosphere_constant_0..5` and `v_atmosphere_constant_extra`. Disabled / no skya / setting not enabled ⇒ `v_atmosphere_constant_1 = (−1,−1,−1,−1)`.
5. **Per draw** (all entry points except albedo and shadow_generate): `render_method.shader flags` bit1 ⇒ constants of `settings[Custom fog setting index]` alone; bit0 ⇒ disabled vector; else the view's set. This is what makes skies look right.
6. **Shader inputs the fog code also needs**: `Camera_Position` (VS) and `g_exposure.r` (PS; `v_exposure.x` for particles). World positions in world units, +Z up.
7. **Patchy fog** (optional second step): one quad + the 12 PS vectors of §5.4 + the 7 atmosphere vectors in the PS block + noise bitmap + scene depth; blend `ONE, INV_SRC_ALPHA`; draw with the transparents. Static state: `m_distance_to_first_sheet = s` after the first frame when `near_z < s`, `m_roll = 0`, offsets advance by wind only.
8. Not needed for a static world view: weather occlusion, weather effects, underwater pass (unless the camera is under water), neta table.

---

### D.9 Open questions

1. **Tool-side postprocess is unread.** `c_sky_atm_parameters::postprocess` and `c_atmosphere_setting::validate_parameters` (declared in `sky_atm_definitions.h:37, 80`) have no body in Ares and no symbol in x360 (name search for `sky_atm`, `c_atmosphere_setting`, `validate_parameters`), and the precompute function is absent from the dll. So unknown: whether values are clamped (zero/negative height scales, `g` = 1), and what an upgraded old-layout tag gets for the missing `Max Fog Thickness` (if it stayed 0 the engine would clamp fog distance to 0.1). `tool.exe.i64` / `halo3_guerilla.exe.i64` exist under `~/Halo/halo3_mcc` but were not opened (task rule: two databases only).
2. **β numbers are a port, not a measurement.** Tried to read the baked vectors from `~/Halo/halo3_dllcache/maps/guardian.map` (2014 build) by searching for the setting's float run (`56, 30`; `0.08, 2.5, 0.75`; `100, 25`): no hits, and common float pairs are nearly absent, so the tag data there is not stored as plain floats. No kit-built map was available. The formula and literals are confirmed twice (Ares, x360); the Catmull-Rom sampling only matters for 475 nm on the `n2_1` curve.
3. **Scenario → sbsp bake.** That tool copies `scenario cluster data` + `atmosphere` palette into `sbsp.atmosphere palette` / cluster `atmosphere index` is inferred from empty loose sbsps; the rule for count mismatches (guardian 25 vs 26) and the `bsp checksum` / `cluster centroids` matching was not read.
4. **Cluster blend geometry.** `sphere_intersects_cluster_portal_internal` and `structure_distance_to_portal` (`structures/structures.cpp:647`) were not read; needed only for the blended path.
5. **x360 vs MCC bodies** were compared by name and by the precompute literals only; the 2007 `m_enabled` / `set_shared_constants` paths were not read (MCC has neither).
6. **Patchy fog first frame.** `get_relative_movement` on the first frame uses zero `m_last_forward/up`; the resulting Euler deltas were not evaluated (affects only the initial noise offset/roll). The dll body could not be decompiled (Hex-Rays "function frame is wrong"); only its literals, constant ids and calls were checked against Ares.
7. **`get_sun_parameters` with no bsp** leaves its outputs unset in Ares (`atmosphere.cpp:487-489` locals); behaviour for a camera outside every bsp with a non-override setting is undefined there.

---

## 6. Level inputs the rest of the frame reads (list only; round 2)

| Input | Source | Read by |
|---|---|---|
| Lightmap probes for objects | §3.8 | object static lighting (`render_objects_static_lighting.cpp`, `c_geometry_sampler`) |
| Default lighting / sky probe | §3.6 | objects and structure without lightmap data |
| Sun direction and colour | §3.7 | decorators, atmosphere |
| Atmosphere constants (default set + per-shader custom sets) | §5 | every lit entry point's vertex shader (`compute_scattering`), sky, particles, lightmap shadows |
| Exposure (`g_exposure`), illum render scale, HDR target stops | §7 | every pixel shader's output conversion; dynamic light intensity scale (`m_lights_view.set_light_intensity_scale`) |
| Cubemaps (cluster lists, per-instance indices, scenario cubemap bitmaps) | §9 | environment-mapped materials on objects and structure |
| Simple light list | `c_lights_view::build_simple_light_draw_list` | decorators (vertex), transparents, first person, patchy fog |
| Scenario-placed lights, light volumes | §9 | dynamic light stage |
| Wind | §9 | decorators, foliage |
| Cinematic lighting palette | scenario `cinematic lighting palette` | object lighting during cinematics |
| Albedo/normal/depth/scene-LDR targets | §7 | lit passes, decals, water, transparents (as extern textures) |
| Cluster of the camera | `get_starting_cluster` | sky, atmosphere, camera fx, weather |

---

## 7. Render targets, camera effects and the post chain

*Part C. Section numbers inside this part are local: a reference such as "section 1.4" or "§1.3" below means C.1.4 / C.1.3.*

**Editor's notes on this part (from the main pass, `tool.exe.i64` read after this part was written):**

- (1) Open question C.7.1 is closed. `c_camera_fx_settings` postprocess is MCC `tool.exe` `0x140C711E0` `(tag, cfxs*, bool editing)`. It confirms C.2.5 exactly `[read]`: exposure — if the `fixed` bit (0x10) is clear, `auto-exposure screen brightness` = 0.035 and the bit is set; `auto-exposure delay` = max(delay, 1/tick rate); brightness = max(brightness, 1e-5) and, when not editing (cache build), **brightness = ln(brightness)/ln 2**. Each of bloom large/medium/small colour: if `fixed` clear → (1, 1, 1), flags 0x11. Self-illum preferred: if clear → (0, 0.05, 0.25), 0x11. **Self-illum scale: if clear → (0.3, 0.05, 0.25), 0x11.** SSAO: if clear → flags 0x13, intensity 1, radius 0.75, z threshold 0.5. Colour grading: if clear → defaults with flags 0x11. Lightshafts: if clear → flags 0x11, pitch 45, heading 0, tint (1, 1, 1), depth clamp 5000, intensity clamp 0, falloff 0.5, intensity 2, blur 1.
- (2) For C.7.2: with that fill, every legacy tag reaches the lightshaft gate with flags 0x11 (bit 0 set) and `intensity clamp` 0, so the pass can run with a zero clamp; authored `s3d_*` structs (0x12) fail the bit-0 test as read. Whether that is the shipped behaviour was not checked in a running game.
- (3) Surface numbers 3/12/13/18/20 in this part agree with the immediates seen in `c_player_view::render` and `setup_targets_albedo` (§1).


Scope: from the end of scene rendering to the display surface, plus the surfaces and constants the scene passes
write through. **MCC (`halo3.dll`) is the truth**; Ares and the 2007 Xbox 360 debug build are used to name things
and are called out where they differ.

Claim markers
- `[read]` — function read. `Ares file:line` = `/Users/camden/Source/MonkeyNuts/Ares/source/...`;
  `MCC sub_…` = address in `halo3.dll.i64`; `360 0x82…` = `halo3_cache_debug.xex` (March-2007 era debug build).
- `[hlsl]` — kit shader source (`tags\shaders\*.hlsl_include`, extracted copies in `r1-h3/hlsl/`), a kind of `[read]`.
- `[tag]` — kit tag + field (`~/Halo/halo3_mcc/tags`).
- `[inferred]` — reasoning from the above; the basis is stated.

MCC function map used below (all `halo3.dll.i64`, found by constants/call shape, checked against Ares bodies):

| Function | MCC address | Ares |
|---|---|---|
| `c_render_surfaces_interface::initialize_surfaces` | `sub_180275BBC` (table `0x180967A30`, 69 × 72 bytes; entries 52–68 filled by static initialiser `sub_180006090`) | `rasterizer_render_targets.cpp:123,1215` |
| `c_render_surface_group::create` / `c_render_surface::create` | `sub_18027526C` / `sub_1802757C8` | `:328` / `:588` |
| `set_render_target` / `set_depth_stencil_surface` / `set_surface_as_texture` | `sub_1802766E0` / `sub_18027632C` / `sub_1802767AC` | `:1436` |
| `setup_render_target_globals_with_exposure` | `sub_180278EE0` | `rasterizer_states.cpp:1999` |
| `setup_targets_static_lighting` / `…_alpha_blend` | `0x180279094` / `0x1802791C4` (named in the idb) | `:2043` / `:2092` |
| `c_player_view::render` / `render_albedo` | `sub_180285378` / `0x180284D34` | `render_player_view.cpp:1386` / `:1251` |
| `c_player_view::setup_camera_fx_parameters` | `sub_1802847A8` | `:1083` |
| `c_camera_fx_values::update` | `sub_1802877EC` | `camera_fx_settings.cpp:616` |
| `choose_valid_parameter` | `sub_180287798` | `:585` |
| `s_real_parameter::calculate_new_value` | `sub_180286CC8` | `camera_fx_settings.inl:72` |
| `s_real_exposure_parameter::calculate_new_value` | `sub_180287288` | `camera_fx_settings.cpp:428` |
| `c_camera_fx_settings::set_defaults(true)` | `sub_180287088` | `:289` |
| `c_screen_postprocess::postprocess_player_view` | `sub_18029C058` | `screen_postprocess.cpp:1775` |
| `postprocess_bloom_buffer` / `downsample_generate` | `sub_18029B38C` / `sub_18029AEA0` | `:1300` / `:1047` |
| `gaussian_blur_fixed` / `gaussian_blur` | `sub_180299CB4` / `sub_180299C24` | `:438` / `:393` |
| `copy` / `apply_binary_op_ex` | `sub_18029966C` / `sub_180299988` | `:236` / `:346` |
| `copy_accumulation_target` (the final composite the player view uses) | `sub_18029A1C0` | `:651` |
| `render_ssao` / `render_lightshafts` | `sub_18029B650` / `sub_18029BA94` | `:1428` / `:1589` |
| `update_color_grading` | `sub_1802A7B94` | `color_grading.cpp:681` |
| video-settings apply (FXAA bit, upscaler) / upscaler present | `sub_1800D862C` / `sub_18027E2CC` | — (MCC only) |

Headline differences MCC vs Ares / 360 (details in place):
1. Surface enum has **69** entries in MCC (Ares 56, 360-debug 63); indices from 3 up are shifted. `[read]`
2. `s_real_parameter` blend speed is divided by `tick_rate / 30` (integer division) in MCC. `[read]`
3. 16 exposure read-back surfaces (Ares 8). `[read]`
4. Render height > 1080: the bloom source is first box-downsampled 2× and the bloom chain runs at ÷8/÷32/÷128. `[read]`
5. Lightshafts gate tests flag bit **0** in MCC (Ares: bit 1). `[read]`
6. `hdr_bloom_intensity`/`use_hdr_bloom_scaling` script globals scale bloom (off by default). `[read]`
7. SSAO, colour-grading LUT, lightshafts, FXAA, upscaler: none exist in the 360 debug build (name search over the whole xex name list for `ssao`, `fxaa`, `lightshaft`, `color_grading`: 0 hits). `[read]`

---

### C.1 Render targets

#### C.1.1 Surface table (MCC)

`initialize_surfaces` loops `0..68` over a static `s_surface_group_description[69]`. Sizes with the `screen_res`
flag (bit 0) are `floor(render_dim / max(param, 1) + 0.5)`; without it the params are literal pixels. `sRGB` on a
colour surface makes `c_render_surface::create` promote the DXGI format to its `_SRGB` variant (28→29, 87→91, …),
so the RTV **and** the SRV convert. `[read: MCC sub_18027526C, sub_1802757C8]`
Names for MCC indices are Ares' names matched by position and description `[inferred]`; the indices marked ✔ are
confirmed by the code that uses them (`[read]`, the functions in the map above).

DXGI: 10 = R16G16B16A16_FLOAT, 20 = D32_FLOAT_S8X24_UINT, 24 = R10G10B10A2_UNORM, 28/29 = R8G8B8A8_UNORM(_SRGB),
34 = R16G16_FLOAT, 35 = R16G16_UNORM, 45 = D24_UNORM_S8_UINT.

| MCC idx | Name (Ares idx) | MCC format | Size | Holds |
|---|---|---|---|---|
| 1 ✔ | `display` (1) | swap-chain buffer viewed as R8G8B8A8_UNORM_**SRGB** (description flags 0x800/0x1000 select another view format; not traced) | render res | final image; HUD/UI drawn on top after post |
| 2 | `shadow_1` (2) | D24_UNORM_S8 | 512² | object shadow depth |
| 3 ✔ | `depth_stencil` (3) | D32_FLOAT_S8X24 | 1× | scene depth, **reversed-Z** (the DOF constants for this format are `1/z_far`, `(z_far−z_near)/(z_far·z_near)`, so d=1 is near) `[read: MCC sub_18029A1C0; Ares screen_postprocess.cpp:763]` |
| 4 | (new) second full-res depth-stencil | D32F_S8X24 | 1× | not traced |
| 5 ✔ | (new) half-res depth-stencil | D32F_S8X24 | ½ | filled by explicit shader 101 `copy_depth` for half-res transparents (render height > 1080 only) `[read: MCC sub_1802A92EC]` |
| 6 ✔ / 7 ✔ | `depth_stencil_read_only` (4) / half-res read-only | aliases of 3 / 5 | | read-only DSV views; `set_surface_as_texture(3 or 6)` is redirected to 7 while the half-res pass is active |
| 8–11 | `screenshot_composite_16f/8bit`, `screenshot_display`, `…_16i` (5–8) | 16F / RGBA8 / RGBA8 / R16G16B16A16_UNORM | 1× | screenshots only |
| 12 ✔ | **`accum_LDR`** (12) | R8G8B8A8_UNORM_**SRGB** (HDRformat flag 8 → forced fmt 28 + sRGB, no render-mode switch) | 1× | rgb = exposed scene colour, clamped 0..1 by the format; a = blend alpha |
| 13 ✔ | **`accum_HDR`** ("dark") (13) | R8G8B8A8_UNORM_**SRGB** | 1× | rgb = exposed scene colour ÷ 128; a = blend alpha |
| 14 ✔ / 15 | (new) half-res HDRformat pair | RGBA8 sRGB | ½ | 14 = half-res transparents target (bound alone, no RT1), composited back with `copy` (51) 14→12 `[read: MCC sub_1802A92EC, sub_1802A91F8]`; 15 not seen bound |
| 16 / 17 | `post_LDR` / `post_HDR` (14/15) | RGBA8 sRGB | 1× | scratch copy of LDR for the distortion / motion-blur pass (`stretch_rect accum_LDR→post_LDR`) `[read: Ares render_player_view.cpp:892]` |
| 18 ✔ | **`albedo`** (16) | R8G8B8A8_UNORM_SRGB | 1× | albedo pass: rgb = albedo, a = `albedo.w` ("specular mask") `[hlsl albedo_pass.fx:6,30]`; ×SSAO; **copied into `accum_LDR`** before static lighting; reused as the final-composite destination (FXAA input) |
| 19 ✔ | `albedo_debug` (17) | R8G8B8A8_UNORM | 1× | SSAO blur temp |
| 20 ✔ | **`normal`** (18) | R10G10B10A2_UNORM | 1× | xyz = world normal × 0.5 + 0.5, a (2 bit) = `albedo.w` `[hlsl albedo_pass.fx:32]`; cleared to 0x008080FF `[read: Ares rasterizer_states.cpp:1995]` |
| 21 ✔ | `fullscreen_blur` (19) | R8G8B8A8_UNORM | 1× | SSAO raw result; lightshaft mask |
| 22–24, 26 | `aux_reflection`, `aux_refraction`, `aux_bloom`, `aux_star` (20–22, 24) | R16G16B16A16_FLOAT | ¼ | bling/star scratch (bling is off, §4) |
| 25 | `aux_chud_overlay` (23) | R8G8B8A8_UNORM | 1/16 | HUD damage flash |
| 27 ✔ | **`aux_small`** (25) | R16G16B16A16_FLOAT | ¼ (⅛ if height > 1080) | bloom: HDR threshold result, then the **final bloom buffer** |
| 28 ✔ / 29 ✔ | `aux_tiny` / `aux_mini` (26/27) | 16F | 1/16, 1/64 (1/32, 1/128) | bloom levels; `aux_mini.a` feeds exposure |
| 30 ✔ / 50 ✔ | (new) half-res HDR / LDR copies | 16F | ½, created only if height > 1080 | pre-downsample of `accum_HDR` / `accum_LDR` for bloom |
| 31–46 ✔ | `aux_exposure_0..15` (28–35: 8) | R16G16B16A16_FLOAT | 1×1 px | metered log2 luminance, read back on the CPU |
| 47 ✔ / 48 ✔ / 49 ✔ | `aux_small2` / `aux_tiny2` / `aux_mini2` (36–38) | 16F | as 27–29 | bloom source (rgb = thresholded colour, a = luminance) and blur temps |
| 51 ✔ / 52 | `aux_depth_of_field_high_rez` / `…2` (39/40) | R8G8B8A8_UNORM_SRGB | ½ | blurred LDR for DOF |
| 53 | `distortion` (41) | R16G16_FLOAT, 4× MSAA | ½ | screen-space displacement vectors |
| 54–56, 61 | `depth_camera_*` (42–44, 49) | D32F_S8 / RGBA8 320×192; R16G16F 1×; R16G16_UNORM 576×320 | | texture camera |
| 57 / 58 | `aux_water_interaction_height/slope` (45/46) | R16G16F / RGBA8 | 800² | water ripples |
| 59 | `chud_turbulence` (47) | 16F | ½ | HUD |
| 60 | `cortana_effect` (48) | R8G8B8A8_UNORM | 1× | Cortana screen effect |
| 62 | `weather_occlusion` (50) | D24_UNORM_S8 | 512² | weather occlusion depth |
| 63–67 | `dynamic_albedo/accumulation/normal/depth_stencil(+ro)` (51–55) | RGBA8, RGBA8, R10G10B10A2, D32F_S8 | render res ÷ (5, 2.8125) = 384² at 1080p | texture-camera scene |
| 68 | (new) | all-zero description | | not traced |

Xbox 360 (2007 debug build, `360 0x824075f0` + table `0x83CD84C8`, 63 surfaces, a different enum) `[read]`:
`accum_LDR`/`accum_HDR` (indices 9/10 there) take their format from `g_LDR_render_mode` (`0x83CD2CF4` = 3: 8-bit
with sRGB write) and `g_HDR_render_mode` (`0x83CD2CF8` = 2: 8-bit linear storage, the shader writes `sqrt` —
`HDR_gamma2` is set by `360 0x82411678` for non-alpha-blended passes); modes 0/1 are a 10-bit float EDRAM format
with +5 exponent bias resolved to 16-bit. The D3DFORMAT words decode (low 6 bits = GPU texture format, from memory
of the 360 enum, so `[inferred]`) to `A8R8G8B8` for the 8-bit modes, `A2B10G10R10F_EDRAM` → `A16B16G16R16` for modes
0/1, `D24FS8` main depth, `D24S8` 512² shadow, `A16B16G16R16F` bloom chain; 8 exposure surfaces. On 360 `albedo` aliases `accum_LDR`'s memory; in MCC every colour surface is its own texture (the alias
is dropped unless the read-only flag 0x80 is set — `[read: MCC sub_18027526C]`), which is why MCC copies albedo
into `accum_LDR` (§1.3). Retail-360 render modes were not checked (only this debug build was read).

#### C.1.2 The LDR / "dark" HDR pair and the exposure constants

`setup_render_target_globals_with_exposure(view_exposure, illum_scale, HDR_target_stops, alpha_blend)`
`[read: MCC sub_180278EE0; Ares rasterizer_states.cpp:1999]` writes, to both VS and PS:

| Constant | x | y | z | w |
|---|---|---|---|---|
| `g_exposure` / `v_exposure` (`k_ps_exposure` 0x2D0000, `k_vs_exposure` 0x280000) | `view_exposure` | `2^HDR_target_stops` = **128** | 1.0 | 1.0 |
| `g_alt_exposure` / `v_alt_exposure` | `illum_scale` | `illum_scale × view_exposure` | 0 | 0 |
| `LDR_gamma2`, `HDR_gamma2` (bools) | false | false | | |

`g_HDR_target_stops` = 7.0 (`MCC 0x1808AC5C0`, script global `render_HDR_target_stops`; 360: `0x83CD9FF8` = 7.0) `[read]`.
Shader names `[hlsl postprocess.fx:11-17, hlsl_constant_persist.fx:147-150]`: `DARK_COLOR_MULTIPLIER = g_exposure.g`,
`HDR_ALPHA_ADJUST = g_exposure.b`, `LDR_ALPHA_ADJUST = g_exposure.w`, `ILLUM_SCALE = g_alt_exposure.r`,
`ILLUM_EXPOSURE = g_alt_exposure.g`.

What a scene pixel shader does on output:

| Step | Rule | Where |
|---|---|---|
| lit colour | `out.rgb = (diffuse·albedo + specular + self_illum·ILLUM_SCALE + envmap)`, then `out.rgb = (out.rgb·extinction + inscatter·k) × g_exposure.rrr` | `[hlsl entry_points.fx:248-266]` |
| sky | `colour × g_exposure.rrr` | `[hlsl sky_dome_simple.hlsl:46]` |
| emissive sprites (particles, beams, contrails, light volumes, decals, lens flares) | `× ILLUM_EXPOSURE` (= illum_scale × exposure) for the self-lit part, `× exposure` otherwise | `[hlsl particle_render.hlsl:663-678, decal.fx:374-378, lens_flare.hlsl:78]` |
| `convert_to_render_target(color, clamp_positive, ignore_bloom_override)` | `color.rgb = max(color.rgb, 0)`; **RT0** `= (color.rgb, color.a × LDR_ALPHA_ADJUST)`; **RT1** `= (color.rgb / DARK_COLOR_MULTIPLIER, color.a × HDR_ALPHA_ADJUST)`; if `BLOOM_OVERRIDE` is defined and not ignored, RT1.rgb = that value instead; `sqrt` of either if its `_gamma2` bool is set | `[hlsl render_target.fx:24-60]` |
| `…_premultiplied_alpha` | `color.rgb *= color.a` first | `:63-67` |
| `…_multiplicative` | RT0 `= color × LDR_ALPHA_ADJUST` (all four channels); RT1 `= color × HDR_ALPHA_ADJUST` — **no** ÷128 | `:69-101` |
| reading back | `convert_from_render_targets = max(ldr.rgb, dark.rgb × DARK_COLOR_MULTIPLIER)` (squares first if gamma2) | `:118-133` |

`BLOOM_OVERRIDE` is only defined by environment mapping (`env_bloom_override`): the dark target then receives
`max(luminance(reflection) − env_bloom_override.a, 0) × env_bloom_override.rgb × intensity × g_exposure.r`
`[hlsl environment_mapping.fx:153,189]`.

How MCC's formats change the picture `[read + inferred from the formats]`:
- Both targets are 8-bit sRGB; the hardware does the sRGB encode on write and decode on read, and blends in linear.
  The two gamma2 bools are always false, so the shader's `sqrt` path is dead in MCC (on 360 the dark target was
  `sqrt`-encoded for opaque passes).
- LDR holds `clamp(E·L, 0, 1)`; the dark target holds `E·L/128` and so keeps values up to 128× LDR white, at coarse
  precision (LDR white = 1/128 linear ≈ sRGB code 22 of 255).
- The **final composite in MCC samples only the LDR target** (§4 step 9). The dark target is used for bloom
  extraction and metering only. So "HDR" reaches the screen as bloom, never as a wider direct range.

#### C.1.3 Target setup per pass

| Pass | Function | Targets | Notes |
|---|---|---|---|
| albedo | `setup_targets_albedo` | RT0 `albedo`, RT1 `normal`, depth 3 | exposure constants are set here too (decorators are lit in this pass) `[read: MCC 0x180284D34; Ares render_player_view.cpp:1263-1267]` |
| SSAO | `render_ssao` | `albedo` (multiply) | §4 step 0 |
| static lighting, first call (`clear = true, copy_albedo_pc = true`) | `setup_targets_static_lighting` | **`copy` (shader 51) `albedo → accum_LDR`, point**, then RT0 = 13 cleared to 0, then RT0 = `accum_LDR`, RT1 = `accum_HDR` (if `render_to_dark_target`) | `[read: MCC 0x180279094; Ares rasterizer_states.cpp:2043-2090]`. Pixels the lit pass does not cover keep the albedo-pass colour in LDR and 0 in HDR. |
| later calls (first person, water, transparents, end of frame) | same, `clear = false` | RT0 12, RT1 13 | re-sends the exposure constants |
| alpha-blended (first person alpha, lens flares) | `setup_targets_static_lighting_alpha_blend(render_to_HDR, _)` | RT0 12, RT1 13 or none | gamma2 bools = 0 |
| HUD into the scene (`chud_draw_screen_LDR`) | `…_alpha_blend(false)`, then constants `(1, 1, 1)` → `g_exposure = (1, 2, 1, 1)` | RT0 12 only | `[read: Ares render_player_view.cpp:1542-1545]` |
| HUD/UI after post | constants `(1, 1, 1)` | `display` | `:1591` |

`render_to_dark_target = x_settings.m_postprocess || screenshot` — true in play (`m_postprocess` = 1) `[read: MCC sub_180285378, settings bytes at 0x1808AD040]`.

---

### C.2 Camera FX selection

#### C.2.1 Sources and precedence

`c_player_view::setup_camera_fx_parameters(exposure_boost)` gathers four sources and calls
`c_camera_fx_values::update(script, cluster_palette_entry, scenario, default, exposure_boost)`
`[read: MCC sub_1802847A8; Ares render_player_view.cpp:1083-1112]`:

| Level | Source | Notes |
|---|---|---|
| 1 script | `m_window_game_state->m_camera_fx_settings` | set once per map by `set_defaults(true)`: every parameter has `use default` set. No other writer exists (Ares: the only reference besides `update` is `render_game_state.cpp:78`; MCC `sub_180287088` has one caller). So level 1 never wins in the shipped game. `[read]` |
| 2 cluster | camera's cluster → `structure_bsp.clusters[i].camera fx index` (char, −1 = none) → `structure_bsp.camera fx palette[idx]` → its `cluster camera_fx tag` (may be null) | The loose `scenario_structure_bsp` tags have an **empty** palette `[tag: guardian, 010_bsp_*]`. The authored data is `scenario.camera fx palette` + `scenario.scenario cluster data[bsp].camera fx properties[cluster].type` `[tag]`; the runtime reads the sbsp fields `[read]`, so the build copies them `[inferred]`. A previewer reading loose tags must use the scenario's blocks. |
| 3 scenario | `scenario.camera effects` (`cfxs`) | |
| 4 default | `globals.default camera fx settings` → `globals\default.camera_fx_settings` `[tag]` | |

`choose_valid_parameter(script, cluster, scenario, default, offset)` — per parameter struct, by flag bit 0
(`use default (ignore these values)`) `[read: MCC sub_180287798; Ares camera_fx_settings.cpp:585-614]`:

```
p = script.param
if p.use_default:
    if cluster:  p = cluster.param
    if p.use_default:
        if scenario: p = scenario.param
        if p.use_default and default: p = default.param      # taken whatever its own flag says
```

A null level is skipped (the flag of the previous level is re-tested). The last level reached is used even if
its `use default` bit is set.

Parameter flags (`word_flags` per struct; `[tag: camera_fx_settings.json]`, runtime names `[read: Ares camera_fx_settings.h:179-187]`):

| Bit | Tag name | Runtime | Read by |
|---|---|---|---|
| 0 | use default (ignore these values) | `_parameter_use_default_bit` | `choose_valid_parameter` |
| 1 | maximum change is relative | `_parameter_blend_limit_relative_bit` | `s_real_parameter::calculate_new_value` (limit × `|old|`) |
| 2 | auto-adjust target (exposure only) | `_parameter_auto_bit` | exposure update (auto vs fixed target) |
| 3 | double sided bling | `_parameter_double_sided_star_bit` | bling only |
| 4 | fixed! (hidden) | `_parameter_fixed_bit` | no runtime reader (Ares: the enum is its only mention; none of the MCC functions above test 0x10); a tool-side "already upgraded" marker (§2.5) `[inferred]`. It does **not** mean "fixed exposure": exposure is fixed when bit 2 is clear. |

SSAO / colour grading / lightshafts use a `long_flags`: bit 0 `use default`, bit 1 `enable`, bit 4 `fixed!`.

#### C.2.2 Cluster palette entry overrides

Applied inside `update` only when a palette entry exists **and** the exposure parameter did not resolve to the
script level `[read: MCC sub_1802877EC + disassembly 0x18028795D-0x1802879CF; Ares camera_fx_settings.cpp:637-698]`.
Palette flags `[tag: camera_fx_palette_flags]`:

| Bit | Name | What the code does |
|---|---|---|
| 0 | force exposure | target = `forced exposure`; auto bit cleared |
| 1 | force auto-exposure | auto bit set; the auto brightness term = **`forced exposure`** (offset 0x18). The field `forced auto-exposure screen brightness` (0x1C) is never read. |
| 2 | override exposure bounds | min/max = `exposure min` / `exposure max` |
| 3 | override inherent bloom | inherent-bloom target = `inherent bloom` **and** bloom-intensity target = `bloom intensity` |
| 4 | override bloom intensity | never tested |

If bits 0 and 1 are both set, bit 1 is applied second and wins.

#### C.2.3 Per-parameter update (each frame, per player window)

`c_camera_fx_values` fields and how each is produced `[read: MCC sub_1802877EC; Ares :616-786]`:

| Value | From | Rule |
|---|---|---|
| `m_exposure.m_exposure` (stops) | `exposure` struct | §3 |
| `m_exposure_boost` (stops) | screen effects (`screen_effect_sample(...).exposure_boost`) | set directly |
| `m_auto_exposure_sensitivity` | `auto_exposure_sensitivity` | instant (`value = target`) |
| `m_exposure_anti_bloom` | `auto_exposure_anti_bloom` | instant |
| `m_bloom_point` | `bloom_point` | `s_real_parameter` blend |
| `m_bloom_inherent` | `bloom_inherent` (or palette bit 3) | blend |
| `m_bloom_intensity` | `bloom_intensity` (or palette bit 3) | blend |
| `m_bloom_large/medium/small_color` | three colour structs | `value = 0.05·target + 0.95·value` per frame, not tick-scaled |
| `m_bling_intensity/size/angle/count` | bling structs | blend / instant; unused while `m_bling` = 0 |
| `m_self_illum_preferred`, `m_self_illum_scale` | self-illum structs | blend |
| `m_self_illum_exposure` | derived | `(S − preferred) × scale + preferred`, `S = scripted(m_exposure)` (§3.4) |
| `m_ssao`, `m_lightshafts` | structs | copied whole |
| `m_color_grading` | struct | copied when different (80-byte compare); triggers a LUT rebuild and a blend over `blend time` seconds |

`s_real_parameter::calculate_new_value(old, target)` `[read: MCC sub_180286CC8; Ares camera_fx_settings.inl:72-97]`:

```
speed = clamp(blend_speed / (tick_rate / 30), 0, 1)     # MCC only: integer division; 60-tick → ÷2. Ares/360: speed = blend_speed
new   = (1 − speed)·old + speed·target
if blend_limit >= 0:
    limit = blend_limit × (|old| if flag bit 1 else 1)
    new   = old + clamp(new − old, −limit, +limit)
```

It runs once per rendered frame ("percent per frame" in the tag), so adaptation speed follows frame rate.

#### C.2.4 Scripted and screen-effect overrides

| Mechanism | Effect | Where |
|---|---|---|
| `render_exposure <stops> <seconds>`, `render_exposure_fade_in/out`, `render_exposure_full` | animates `m_exposure_stops` and `m_exposure_blend` (smoothstep over game ticks); `scripted(x) = blend·script_stops + (1 − blend)·x + bias`; auto-exposure is paused while `blend > 0` and for 3 frames after | `[read: Ares camera_fx_settings.cpp:154-270]` |
| `render_autoexposure_enable <bool>` | forces the "auto-exposure disallowed" flag | `:147` |
| `render_autoexposure_instant <frames>` | fast adapt: `exposure = 0.1·exposure + 0.9·target` for N frames | `:199, 464-467` |
| `render_exposure_set_environment_darken <stops>` | `bias = −stops`, dynamic-light scale ×`2^stops` | `:213-219` |
| screen effects (`s_screen_effect_settings`) | `exposure_boost` (stops, additive); hue, saturation, contrast, gamma, colour filter and floor for the composite (§4 step 9) | `[read: Ares render_player_view.cpp:1426-1428, screen_postprocess.cpp:1786-1802]` |
| debug globals | In MCC the hs-global table has a **null address** for `render_exposure_stops`, `render_tone_curve`, `render_tone_curve_white`, `render_exposure_lock`, `render_bloom`, `render_bling`, `render_postprocess`, `render_accum`: scripts cannot change them, so `g_exposure_stops` stays 0 and `x_settings` stays at its static values. `render_HDR_target_stops` is bound (7.0). | `[read: MCC hs-global table 0x1808A9000]` |

#### C.2.5 What the build writes into a `cfxs` tag (matters when reading loose tags)

The loose kit tags exist in four layouts `[tag: all 53 `*.camera_fx_settings`]`: 11 structs (`globals\default` only: no
sensitivity / anti-bloom / colours / self-illum, and three obsolete structs), 13 (no self-illum: guardian, deadlock,
riverworld, snowbound, zanzibar, outskirts_fx, epilogue, menu, lighting_reference), 15 (most), 18 (MCC `s3d_*`: with
SSAO, colour grading, lightshafts). The compiled struct is always the full 368 bytes
`[read: Ares camera_fx_settings.h:243-266]`. Two tool-side rules follow from data:

1. **`auto-exposure screen brightness` is stored as `log2(value)` in the cache.** March-2007 `mainmenu.map`
   (uncompressed, big-endian): the menu `cfxs` has −4.3219 = log2(0.05) where the loose tag has 0.05, and the default
   `cfxs` has −4.8365 = log2(0.035). `[read: cache bytes at 0x2953664 and 0x29F5024]` The runtime uses the field
   untouched as a stops offset `[read: MCC sub_1802877EC]`. MCC caches could not be checked the same way (the tag
   section is not stored in the clear: no group fourcc is findable in `guardian.map`), so for MCC this is `[inferred]`.
2. **Structs added after a tag was saved are filled with fixed values and marked `use default | fixed` (0x11).**
   Every kit tag that carries the later structs untouched has exactly these, and the 2007 cache shows the same
   pattern for the colours in the default tag `[tag + read: cache]`:

| Struct absent in the saved tag | Fill observed |
|---|---|
| exposure: brightness, delay | 0.035 (→ log2), 0.0333 s; flag `fixed` added; auto bit **not** added |
| auto-exposure sensitivity, anti-bloom | flags 0, value 0 (2007 default tag) |
| bloom large / medium / small colour | flags 0x11, (1, 1, 1) |
| self-illum preferred | flags 0x11, (0, max change 0.05, blend 0.25) |
| self-illum scale ("exposure change") | flags 0x11, (**0.3**, 0.05, 0.25) |
| SSAO | flags 0x13 (`use default | enable | fixed`), (1, 0.75, 0.5) — seen on `s3d_lockout`, `s3d_powerhouse`, `s3d_waterfall` |
| colour grading, lightshafts | not observable (no kit tag has them untouched) |

   The self-illum row is `[inferred]`: no cache was read for it, and it disagrees with the earlier project note that
   absent structs take `set_defaults` (scale 1.0). See open question 1.

#### C.2.6 Final values the frame uses

`[read: MCC sub_1802847A8; Ares camera_fx_settings.inl:163-199]`, with `S = scripted(m_exposure.m_exposure)`:

| Value | Formula |
|---|---|
| `m_render_exposure` (→ `g_exposure.x`) | `2^(S + g_exposure_stops + m_exposure_boost) × tone_curve_white_point / 1.4938016` — white point = 1.0, so **`0.66943 × 2^stops`** |
| `m_illum_render_scale` (→ `g_alt_exposure.x`) | `2^(m_self_illum_exposure − S)` = `2^((S − preferred)·scale + preferred − S)` |
| dynamic-light intensity scale | `m_illum_render_scale × scripted m_light_intensity_scale` (MCC multiplies both in `setup_camera_fx_parameters`) → multiplies every dynamic light colour `[read: Ares render_lights.cpp:367-369, 740-742]` |
| `g_HDR_target_stops` | 7.0 |

---

### C.3 Exposure

#### C.3.1 Fixed vs auto

`s_real_exposure_parameter::calculate_new_value(exposure, flags, target, brightness, min, max)`
`[read: MCC sub_180287288; Ares camera_fx_settings.cpp:428-484; 360 0x824592b8]`:

```
if flags.auto (bit 2):
    target = exposure.m_prev_exposure + brightness − M        # brightness = log2 of the tag value (§2.5); M = metered log2 luminance (0 until 3 results are queued)
# else: target = the struct's "exposure" field (stops), or the palette's forced exposure
m_prev_exposure = m_exposure
target = clamp(target, min, max)
if autoexposure allowed: history[index++ % 60] = target
if fast adapt:            m_exposure = 0.1·m_exposure + 0.9·target
elif (m_exposure < target and m_exposure < min(history, N)) or
     (m_exposure > target and m_exposure > max(history, N)):
    speed = min(|m_exposure − target| × 0.05, clamp(blend_speed / (tick_rate/30), 0, 1))
    if not exposure_lock and autoexposure allowed:
        m_exposure = (1 − speed)·m_exposure + speed·target
```

`N = clamp(int(tick_rate × auto_exposure_delay), 1, 60)` history entries (one per frame). The exposure only moves
once every target in the last N frames is on the same side of it. `maximum change` is **not** used for exposure.
The same blend applies to a fixed target, so a fixed exposure is still approached gradually from the initial 0.
Initial state at map load: `m_exposure` = script target = 0, history all 0 `[read: Ares camera_fx_settings.inl:201-218]`.

#### C.3.2 Metering (what `M` is)

| Step | Detail | Where |
|---|---|---|
| source | `aux_small2.a` — luminance `dot(C, (0.299, 0.587, 0.114))` of the ¼-res bloom source, `C = max(4×4 box of accum_HDR × 128, 4-tap of accum_LDR)`; this is post-exposure, pre-tone-curve | `[hlsl downsample_4x4_block_bloom.hlsl:31-42, …_LDR.hlsl:32-43]` |
| reduce | two `downsample_4x4_gaussian` passes → `aux_mini` (1/64 of render res; 30×17 at 1080p) | `[read: MCC sub_18029AEA0]` |
| meter | `exposure_downsample` (shader 35) into a 1×1 16F surface: 32 bilinear taps at offsets x ∈ {−3,−1,1,3}, y ∈ {−7,−5,…,7} mini-texels about the screen centre; weight `w` = green of `shaders\default_bitmaps\bitmaps\auto_exposure_weight` (default bitmap 7) at the same screen position | `[hlsl exposure_downsample.hlsl:14-31]`, `[tag: rasterizer_globals default bitmaps[7]]` |
| value | `M = s·log2(1e-5 + Σw·I/Σw) + (1 − s)·(Σw·log2(1e-5 + I)/Σw)`, `s = m_auto_exposure_sensitivity` (0 = geometric mean, 1 = arithmetic mean) | same |
| read-back | surfaces rotate through 16; the CPU reads the R half-float of the surface queued 3 frames earlier | `[read: MCC sub_18029AEA0, sub_180287288]` |

Steady state `[inferred from the formula]`: `M = brightness`, i.e. the weighted mean LDR-unit luminance equals the
tag's `auto-exposure screen brightness` (0.045 guardian, 0.05 jungle), unless the clamp `[min, max]` holds the
exposure. In stops: `E = clamp(log2(B / (0.66943 · L̄_scene)), min, max)`.

#### C.3.3 What exposure does to the lit pass

Everything is multiplied by `g_exposure.x = 0.66943 × 2^stops` in the pixel shader before it is written (§1.2).
There is no later exposure multiply in post: `m_postprocess_exposure` (1.0) is only used by the debug surface copy.

#### C.3.4 Self-illumination

Self-illum radiance is multiplied by `ILLUM_SCALE` before the exposure multiply, so its net scale is
`2^m_self_illum_exposure × 0.66943`. With `scale = 1` self-illum follows exposure fully; with `scale = 0` it is
pinned at `preferred` stops. With the values §2.5 infers for shipped levels (preferred 0, scale 0.3):
`illum_scale = 2^(−0.7·S)` — at S = 2 stops, self-illum and dynamic lights are drawn at 0.38× of what exposure
alone would give.

---

### C.4 Post chain, in order

`x_settings_internal` in MCC (`0x1808AD040`) `[read]`: `m_postprocess` 1, `m_accum` 1, `m_bloom_source` 2,
`m_accum_filter` 1, **`m_bloom` 1, `m_bling` 0, `m_persist` 0**, `m_downsample` 0, `m_postprocess_exposure` 1.0,
`m_tone_curve` 1, `m_tone_curve_white_point` 1.0, `m_auto_exposure_lock` 0.
Explicit shader index → shader `[tag: globals\rasterizer_globals.rasterizer_globals, explicit shaders[i]]`:
7 `copy_rgbe_to_rgb`, 10 `add`, 11 `blur_11_horizontal`, 12 `blur_11_vertical`, 18 `final_composite`,
33 `final_composite_dof`, 34 `kernel_5`, 35 `exposure_downsample`, 39 `downsample_4x4_block`,
48 `downsample_4x4_block_bloom`, 49 `downsample_4x4_gaussian`, 51 `copy`, 66 `bloom_add_alpha1`,
67 `downsample_4x4_block_bloom_ldr`, 93 `fxaa`, 95 `ssao`, 96 `ssao_blur`, 97 `lightshafts`, 98 `radial_blur`,
101 `copy_depth`.

`copy(shader, src, dst, filter, address, scale)` sets `ps_postprocess_pixel_size = 1/src dims`,
`ps_postprocess_scale = scale`, draws a full-screen quad at dst size. `apply_binary_op_ex` binds two sources
(a missing one → transparent black) and takes the pixel size from source 0. `[read: MCC sub_18029966C, sub_180299988]`
`tex2D_offset(s, uv, x, y)` samples at `uv + (x, y) × pixel_size` `[hlsl texture.fx]`. Surface numbers are MCC's.

| # | Step | Function | In → out | Shader | Constants |
|---|---|---|---|---|---|
| 0 | **SSAO** (MCC only; runs right after the albedo pass, before lighting) | `render_ssao` | depth 3 + normal 20 + 4×4 noise → 21; blur → 19; blur → **18 albedo with multiply blend** | 95, 96, 96 | on iff `s_nUseSSAO == −1 ? (m_ssao.flags & 2) : s_nUseSSAO == 1`. `s_nUseSSAO` (`0x1846BBA18`) is zero-initialised and only written by script `ssao_enable`, so **off unless a script turns it on**. Params `(radius, 16, 1/z_threshold, intensity)`. `[read: MCC sub_18029B650]` |
| — | scene passes | | | | static lighting, shadows, dynamic lights, first person, water, transparents |
| — | distortion + motion blur (not post) | `apply_distortions` | `accum_LDR` → `post_LDR` copy, then displacement back into `accum_LDR` | 37 / 81 | LDR only; before lens flares and the HUD-in-scene pass `[read: Ares render_player_view.cpp:855-900]` |
| 1 | hue/saturation + gamma constants | `postprocess_player_view` | — | — | 4×3 matrix `saturation × colour filter × hue` (§ step 9); `ps_postprocess_contrast = clamp(1 + gamma_enhance − gamma_reduce, 0.01, 10)` `[read: MCC sub_18029C058; Ares rasterizer_hue_saturation.cpp:192-244]` |
| 2 | (MCC, height > 1080 only) pre-downsample | same | 13 → 30, 12 → 50 (½ res, 16F) | 39, 4×4 box | bloom then reads 30/50 instead of 13/12 |
| 3 | **bloom threshold, HDR** | same | `accum_HDR` → `aux_small` 27 | 48 | `intensity_vector = (0.299, 0.587, 0.114)`; `scale.x = T`, `scale.y = m_bloom_inherent`. `C = box4×4(dark) × 128`; `I = dot(C, iv)`; `out = (C × max(I·inherent, I − T)/I, I)` |
| 4 | **bloom threshold, LDR, max with HDR** | same | `aux_small` 27 + `accum_LDR` → `aux_small2` 47 | 67 | same curve on LDR; `out = max(float4(bloom_ldr, I_ldr), small[pixel])` per channel. The pixel size is that of source 0 (`aux_small`), so the four LDR taps sit ±4 full-res pixels from the block centre (a sparse sample, not a 4×4 box). |
| 5 | downsample + exposure meter | `downsample_generate` | 47 → `aux_tiny` 28 → `aux_mini` 29 → `aux_exposure_n` | 49, 49, 35 | 9-tap separable-style gaussian at offsets {−2, 0, 2}, weights (¼,½,¼)⊗(¼,½,¼) `[hlsl downsample_4x4_gaussian.hlsl:20-28]`; meter §3.2 |
| 6 | **bloom, large** | `gaussian_blur_fixed(29, 49, I·L)` | 29 → 49 → 29 | 11 then 34 | see kernels below; output × `(I·L.rgb, 1)` |
| 7 | **bloom, medium** | `apply_binary_op_ex` + blur | `tiny2 48 = (I′·M) × tiny 28 + mini 29`, alpha = 1; blur 48 (temp 28) | 66; 11, 34 | bilinear upsample of the coarser level |
| 8 | **bloom, small** | same | `small 27 = (I′·S) × small2 47 × tiny2.a + tiny2 48`; blur 27 (temp 47) | 10; 11, 34 | final bloom in `aux_small` 27, alpha = 1 |
| 8b | DOF prepare (only if cinematic DOF is on or the observer DOF is active) | `postprocess_player_view` | `accum_LDR` → 51 (½ res), then 11-tap H + 11-tap V blur via 52 | 51; 11, 12 | |
| 9 | **final composite**: bloom add, hue/sat, gamma, tone curve, colour-grading LUT | `copy_accumulation_target` | s0 `accum_LDR` (point); s1 = transparent black (`m_accum` = 1 has bit 1 clear, so `accum_HDR` is **not even bound**; the shader does not sample it either); s2 `aux_small` (bilinear, clamp); s6/s7 two 16³ LUTs → **`albedo` 18** if FXAA or lightshafts will run, else `display` | 18 (`final_composite`), or 33 with DOF | below |
| 10 | lightshafts (MCC only) | `render_lightshafts` | 18 + depth → 21 → 27 → 47 → 27 → **additive** onto 18 | 97, 49, 98, 98, 51 | on iff `(m_lightshafts.flags & 1) && s_bUseLightShafts` (default 1) `[read: MCC sub_18029C058]`. Note: bit 0, not the `enable` bit (open question 2). Pass list `[read: Ares screen_postprocess.cpp:1589-1773]`; in MCC only the gate and the shader indices of the calls were checked. |
| 11 | **FXAA** (MCC only) | `postprocess_player_view` | 18 → `display` | 93 | on unless throttle flag 0x10 is set, which `sub_1800D862C` does when a host video-settings byte is 0 (taken to be the anti-aliasing option `[inferred]`); FXAA 3.11 PC, quality preset 12, luma from alpha `[hlsl fxaa.hlsl:15-17]`; `k_vs_fxaa_texel_size = 1/dims(18)` |
| 12 | upscaler (MCC only, optional) | `sub_18027E2CC` | `display` → host | — | video-settings upscale mode 1–4 hands the display surface to the MCC host |
| 13 | HUD, UI, fades | `c_player_view::render` | onto `display` | — | exposure constants `(1, 1, 1)` |

Not in the world-frame chain in MCC `[read: no caller in the functions above]`: `hdr_retrieve` (an empty PIX
section is all that is left, Ares `screen_postprocess.cpp:1137-1148`), `gamma_correct` and `apply_color_matrix`
(screenshots only, `main_screenshot.cpp:902,1077`), `downsize_2x_*`, `apply_bloom_curve`, `add_downsampled`,
`downsample_4x4_gaussian_bloom*`, `final_composite_zoom`, persistence, bling/star (`m_bling` = 0).
There is no separate gamma pass: the sRGB encode is the render-target format.

**Threshold** (steps 3–4) `[read: MCC sub_18029C058; Ares :1822-1856; 360 0x82428740]`:

```
A = max(2^((S + g_exposure_stops + m_exposure_boost) × m_exposure_anti_bloom), 1)
T = A × (white_point / 1.4938016) × m_bloom_point          # = 0.66943 × bloom_point when anti-bloom = 0
bloom_luma = max(I × m_bloom_inherent, I − T)               # colour keeps its hue: C × bloom_luma / I
```

`I′` (steps 7–8) = `m_bloom_intensity × (hdr_bloom_intensity if use_hdr_bloom_scaling else 1)`; `use_hdr_bloom_scaling`
(`0x1846BBA1C`) is false unless a script sets it, `hdr_bloom_intensity` = 0.35 (`0x1808AD03C`) `[read: MCC sub_18029B38C]`.
Step 6 uses plain `m_bloom_intensity`.

**Blur kernels** (`gaussian_blur_fixed`) `[read: MCC sub_180299CB4, table 0x1808012A0]`, `[hlsl blur_11_horizontal.hlsl:70-85, kernel_5.hlsl]`:
horizontal = 5 bilinear taps at x offsets (−4.1, −2.3, −0.5, +1.3, +3.1), y + 0.5, weights (10, 120, 252, 120, 10)/512;
vertical (`kernel_5`) = taps at (x + 0.5, y + {−4.1, −2.3, −0.5, 1.3, 3.1}), weights
(0.01953125, 0.234375, 0.4921875, 0.234375, 0.01953125), then × scale. Together: an 11×11 binomial
(1, 10, 45, 120, 210, 252, 210, 120, 45, 10, 1)/1024 per axis, centred. One H + one V pass per level.

So: `bloom = G(I′·S·B0 + up(G(I′·M·B1 + up(G(I·L·B2)))))`, `B0` = step 4 output (¼ res), `B1`, `B2` = its two
gaussian 4× reductions, `G` = the 11×11 blur at that level, `up` = bilinear.

**Final composite** `[hlsl final_composite_base.hlsl:95-132]`, constants `[read: MCC sub_18029A1C0; Ares :804-838]`:

```
combined = accum_LDR(texcoord)                       # default_combine_optimized: LDR only
bloom    = aux_small(texcoord × bloom_xform.xy + .zw)   # xform = (1, 1, 0, 0)
blend    = combined + bloom                          # the non-pc form combined·bloom.a + bloom.rgb is identical here: bloom.a = 1
blend    = mul(float4(blend, 1), hue_saturation_matrix)         # 4×3
lum      = dot(blend, 0.333);  if lum > 0: blend *= pow(lum, contrast.x) / lum
c        = min(blend, tone.x)
result   = ((c·tone.w + tone.z)·c + tone.y)·c
result   = lerp(LUT0(result·15/16 + 1/32), LUT1(…), cg_blend_factor.x)
alpha    = sqrt(dot(result, (0.299, 0.587, 0.114)))             # FXAA luma
```

| Constant | Formula | Value with white point 1 |
|---|---|---|
| `tone_curve_constants` | `k = 1.4938016 / white_point`; `(1.4938016/k, 1.00414944·k, 0·k², −0.15·k³)` | `(1.0, 1.5, 0, −0.5)` → **`f(c) = 1.5·c − 0.5·c³`, c clamped at 1** |
| `intensity` | `(1, m_bloom_intensity, m_bling_intensity, 0.5)` | unused by the shader |
| `cg_blend_factor.x` | `g_fColorGradingBlendFactor`, += `dt / blend_time`, capped at 1 | |
| hue/sat matrix | `saturation(1 + saturate − desaturate) × scale(filter·(1 + 10·ce²)) with offset (−floor − ce²) × hue(hue_right − hue_left)`, `ce = contrast_enhance` | identity with no screen effect `[inferred: needs the screen-effect defaults]` |
| `ps_postprocess_contrast.x` | `clamp(1 + gamma_enhance − gamma_reduce, 0.01, 10)` | 1 |

In scene-exposed units (before the 0.66943 factor) the curve is `1.00414944·x − 0.15·x³`, peaking at 1.0 when
x = 1.4938016; that is why the exposure carries `white_point / 1.4938016`.

**Colour-grading LUT** `[read: MCC sub_1802A7B94 (fill); Ares color_grading.cpp:108-141 (creation, format), 681-]`: two 16×16×16
`B8G8R8A8_UNORM` (linear) textures. Cell `(r, g, b)` starts as `(r, g, b)/16` (index × 0.0625, not /15); if
`(m_color_grading.flags & 2) && s_bUseColorGrading` (default 1) the tag's curves, brightness/contrast, HSLV, colorize,
selective colour and colour balance are applied on the CPU; then clamp, × 255, truncate. The shader addresses
texel centres, so input x reads cell `15·x`:
**with grading off the LUT still scales the image by 15/16** (1.0 → 239/255 linear), with 8-bit truncation at the
16 nodes. This is in the shipped chain for every level. Grading is authored only in the `s3d_*` tags `[tag]`.

DOF combine (shader 33) `[hlsl DOF_filter.fx]`: `z = 1/(bias + depth·scale)`;
`blur = min(max(|z − focus| − half_width, 0) × aperture, max_blend)`; `lerp(LDR, blurred, blur²)`.

---

### C.5 In a level vs with none

#### C.5.1 Nothing authored

If the scenario has no `camera effects` and the cluster has no palette entry, every parameter falls to
`globals\default.camera_fx_settings`. Of 49 kit scenarios 45 reference a `cfxs`; the 4 without are
`levels\reference\audio`, `levels\shared\cache\campaign_shared(_usage)`, `levels\test\box` `[tag]`.

| Parameter | `globals\default` `[tag]` | Hard-coded `set_defaults` (only if the globals tag is missing too) `[read: MCC sub_180287088]` |
|---|---|---|
| exposure: flags / target / max change / blend | 0x0000 (fixed, **not auto**) / 0 stops / 0.05 / 0.01 | use-default + relative + **auto** / 0 / 0.05 / 0.05 |
| exposure min / max | −6 / +6 | −6 / +6 |
| auto brightness / delay | absent → 0.035, 0.0333 s (§2.5; unused while not auto) | unset / 0.5 s |
| sensitivity / anti-bloom | absent → 0 / 0 (§2.5) | 0 / 1.0 |
| bloom point (limit, speed) | 1.2 (0.1, 0.15) | 1.5 (0.1, 0.15) |
| inherent bloom | 0.2 (0.01, 0.15) | 0.06 (0.01, 0.15) |
| bloom intensity | 0.2 (0.05, 0.25) | 1.0 (0.05, 0.25) |
| bloom large / medium / small colour | absent → (1, 1, 1) (§2.5) | (1, 1, 1) |
| self-illum preferred / scale | absent → 0 / 0.3 `[inferred]` | 0 (0.05, 0.2) / 1.0 (0.05, 0.1) |
| SSAO | absent | flags 3, intensity 1, radius 0.75, z threshold 0.5 |
| colour grading | absent | flags 1, blend time 0.5 |
| lightshafts | absent | flags 1, pitch 45, heading 0, tint 1, depth clamp 5000, intensity clamp 0, falloff 0.5, intensity 2, blur 1 |
| bling (unused) | 1 / 128 / 45 / 3 | 1 / 250 / 45 / 3 |

Result with the default tag: fixed exposure 0 stops → `g_exposure.x` = 0.66943; `T` = 0.66943 × 1.2 = 0.803;
inherent 0.2; bloom intensity 0.2 on each of the three levels, white tints.

#### C.5.2 The two example levels

| | `levels\multi\guardian\guardian` | `levels\solo\010_jungle\sky\jungle_fx` |
|---|---|---|
| scenario `camera effects` | this tag `[tag]` | this tag `[tag]` |
| cluster palette | none; all 25 clusters = NONE `[tag]` | scenario palette: `brighter` (flags 0x0C: bounds 0.6–3.5, inherent 0.1, intensity field 0) and `underwater` (flags 0x09: forced exposure −10 stops, inherent 1.5, intensity field 0), both pointing at `jungle_fx`; used by 10 clusters of `010_bsp_030` and 2 of `010_bsp_050`; all other clusters NONE `[tag]` |
| exposure flags | 0x14: auto + fixed | 0x14 |
| exposure target / max change / blend | 0 / 0.2 / 0.02 | 0 / 0.05 / 0.04 |
| min / max (stops) | 1.25 / 2.5 | 0.5 / 3.3 |
| auto brightness / delay | 0.045 / 0.0333 s | 0.05 / 0.0333 s |
| sensitivity / anti-bloom | 0.2 / 0 | 0.5 / 0 |
| bloom point | 1.5 (1, 1) | 1.2 (0.1, 0.15) |
| inherent bloom | 0.1 (1, 1) | 0.1 (1, 0.1) |
| bloom intensity | 0.1 (1, 1) | 0.85 (0.05, 0.25) |
| large / medium / small colour | all `use default` → (1, 1, 1) | large (0.984, 0.569, 0.224), medium (0.973, 0.796, 0.486), small `use default` → (1, 1, 1) |
| self-illum | structs absent (§2.5) | both `use default` (0 / 0.3 in the tag) |
| derived: exposure multiplier range | 0.66943 × 2^[1.25, 2.5] = 1.59 … 3.79 | 0.66943 × 2^[0.5, 3.3] = 0.95 … 6.59 |
| derived: `T` | 1.004 | 0.803 |

In jungle's `brighter` and `underwater` clusters palette bit 3 also sends the bloom-intensity target to the entry's
`bloom intensity` = 0 (§2.2), so bloom fades out there (blend 0.25 per frame, ÷2 at 60 ticks, capped at the tag's
max change 0.05 per frame).

---

### C.6 What a previewer needs

Minimum for the engine's brightness and contrast with a **fixed** exposure `E` (stops):

1. Lit pass output: `rgb × 0.66943 × 2^E`, after fog; self-illum pre-multiplied by `illum_scale = 2^((E − p)·s + p − E)`
   (p = preferred, s = scale; open question 1 decides s); dynamic light colours × the same `illum_scale`.
2. Two views of that result: LDR = clamp to [0, 1]; HDR = unclamped (a float target can stand in for the ÷128
   dark target; the engine's is 8-bit sRGB and quantises).
3. Bloom source at ¼ res: `max(thr(box4×4(HDR)), thr(LDR sample))`, `thr(C) = C × max(I·inherent, I − T)/I`,
   `I = dot(C, (0.299, 0.587, 0.114))`, `T = 0.66943 × bloom_point × max(2^(E·anti_bloom), 1)`.
4. Two 4× gaussian reductions; per level one 11-tap binomial H + V blur; combine
   `G(I·S·B0 + up(G(I·M·B1 + up(G(I·L·B2)))))` with the three tints and `bloom intensity`.
5. Composite: `c = min(LDR + bloom, 1)`; `out = 1.5c − 0.5c³`; `out × 15/16` (the identity grading LUT);
   write as sRGB. Hue/saturation/gamma are identity without screen effects.
6. Choose the level's values by §2.1: cluster palette entry's tag → scenario `camera effects` → `globals\default`, per
   struct by flag bit 0; then palette-entry overrides (§2.2). For a fixed-exposure view of an auto level, pick `E`
   inside the tag's `[min, max]` (the engine can only ever be in that range).
7. For a non-auto tag, `E` = `clamp(exposure, min, max)`.

What auto-exposure adds:

8. Luminance `I` (alpha of the bloom source) reduced to 1/64 res, then the 32-tap weighted meter
   `M = s·log2(mean I) + (1 − s)·mean(log2 I)` with the `auto_exposure_weight` bitmap.
9. `target = clamp(E_prev + log2(brightness) − M, min, max)`; move `E` toward it by
   `min(|E − target|·0.05, blend_speed)` per frame, only when the last `N = tick_rate × delay` targets agree in
   direction; 3-frame read-back latency.
10. Per-frame blending of bloom point / inherent / intensity (speed + max change) and tints (5% per frame) when the
    camera changes cluster.

Optional, MCC only: FXAA (on by default), SSAO (off unless scripted), colour grading and lightshafts (`s3d_*` tags only).

---

### C.7 Open questions

1. **Absent `cfxs` structs at build time** (self-illum scale 0.3 vs 1.0; SSAO/colour grading/lightshafts flags of
   legacy tags). Tried: read all 53 kit tags (uniform `0x11` fills, §2.5); read the March-2007 `mainmenu.map` compiled
   structs (confirms log2 brightness and the colour fill, but predates self-illum); MCC `.map` files could not be read
   directly (no tag fourcc found in the clear); the runtime has no tag postprocess (360 debug: `set_defaults` is only
   called from the `c_player_view` constructor; MCC: only from map initialisation). Not tried:
   `c_camera_fx_settings::postprocess` / `initialize_on_new` in H3 `tool.exe` or Guerilla (databases not open to me).
   This decides self-illum and dynamic-light brightness in almost every level and should be settled there.
2. **Lightshafts gate.** MCC tests `m_lightshafts.flags & 1` (`test byte ptr [r12], 1` at `0x18029C3B6`); Ares has
   bit 1, and SSAO in the same DLL tests bit 1. Bit 0 is `use default` in the tag definition, so as read, authored
   lightshafts (`s3d_*`, flags 0x12) would not draw and a chain that ends on a `use default` struct would. Whether
   the tool rewrites these flags is the same unknown as question 1. Not checked in a running game.
3. **`pc` define in the MCC shader build.** `default_calc_blend` and `downsample_4x4_gaussian` branch on it. The
   composite result is the same either way (bloom alpha is 1); the gaussian's only difference is a 1e-8 bias. The
   compiled `final_composite` bytecode was not disassembled.
4. **Is SSAO ever on in the shipped game?** `s_nUseSSAO` lives in zero-initialised data and its only writer is the
   `ssao_enable` script function. No `ssao_enable` / `lightshafts_enable` / `color_grading_enable` text exists in the
   kit's `data\` scripts or in any of the 76 `*.scenario_hs_source_file` tags (grep). Compiled scripts store opcode
   indices, so a call compiled into a scenario without its source would not show up; and the MCC host could run
   console commands. Not checked in a running game. The `s3d_*` tags all author SSAO with `enable` set.
5. **Retail 360 render modes.** Formats in §1.1 come from the 2007 debug build's defaults (LDR mode 3, HDR mode 2).
6. **New MCC surfaces 4 and 68**, and the description flags 0x200/0x400 (passed to the viewport setup): not traced.
7. **Screen-effect defaults** (`s_screen_effect_settings::set_defaults`, the colour filter in particular) and
   `g_motion_blur_enabled`'s default in MCC: not read.
8. **HDR display output** (display flags 0x800/0x1000, `use_hdr_bloom_scaling`): only the SDR path was read.
9. **The 15/16 scale of the identity grading LUT** (§4) is read from the LUT fill and the shader's addressing; it was
   not compared against a captured frame (scene white would top out near sRGB 248).
10. **Half-res transparents above 1080 lines** (surfaces 5, 7, 14; `sub_1802A92EC`): which transparents carry the
    per-entry flag was not traced.

---

## 8. Water

*Part B. Section numbers inside this part are local: a reference such as "section 1.4" or "§1.3" below means B.1.4 / B.1.3.*

**Editor's notes on this part (from the main pass):**

- (1) Q4/Q5 below are answered by `submit_extern_texture` — Ares `render_methods/render_method_submit.cpp:671–683`; MCC `0x180288510`: the `scene_ldr_texture` extern binds `g_accum_LDR_hack ? _surface_post_LDR : _surface_accum_LDR`, clamp, bilinear, and sets `k_ps_texture_size`. `render_shading` raises the hack, so water samples the `post_LDR` copy made at the head of `render_water` while it draws into `accum_LDR`.
- (2) Opaque structure passes skip water parts in MCC too: `render_cluster_mesh_part` `0x18028025C` tests `part + 13 & 8` before anything else (§2.3).


Evidence tags: `[read]` = read in source (Ares file:line and/or IDA function + address), `[tag]` = kit tag + field, `[inferred]` = deduction, stated as such.
Ares paths are relative to `/Users/camden/Source/MonkeyNuts/Ares/source/`. HLSL paths are files in `/private/tmp/claude-501/s/040677744439/scratchpad/r1-h3/hlsl/` (`water_shading_fx` = `water_shading.fx`).
IDA databases: **MCC** = `halo3.dll.i64` (current game, stripped), **360** = `halo3_cache_debug.xex.i64` (8 March 2007 debug build, symbols).

MCC function map used below (all `[read]`, found from the string `"interaction ripples"` and call shape):

| Function | MCC `halo3.dll` | 360 debug |
|---|---|---|
| `c_water_renderer::initialize` | `0x180281034` | `0x8248dcd8` |
| `c_water_renderer::update_water_part_list` | `0x1802814D4` | `0x8248e2f8` |
| `c_structure_renderer::update_water_structure_part_list` | `0x18027F6F0` | `0x82438ef8` |
| `c_water_renderer::is_active_ripple_exist` | `0x1802818CC` | (absent) |
| `c_water_renderer::ripple_add` / `ripple_update` | `0x180281908` / `0x180281ED0` | `0x8248e7b0` / `0x8248ee50` |
| `c_water_renderer::ripple_apply` | `0x180281F78` | `0x8248efa8` |
| `c_water_renderer::ripple_slope` | inlined in `c_player_view::render` | `0x8248f188` |
| `c_water_renderer::render_shading` | `0x18028218C` | `0x8248f310` |
| `c_water_renderer::render_cluster_parts` | `0x18028237C` | `0x8248f780` |
| `c_water_renderer::render_water_part` | `0x18028250C` | `0x8248f940` |
| `c_player_view::render_water` (underwater fog + tessellation call inlined) | `0x18028443C` | `0x8245bf10` |
| `c_player_view::render` | `0x180285378` | — |
| water patch draw helper (`DrawIndexedInstanced(675, n, 0,0,0)`) | `0x1802A36C4` | — |

The 360 database is a pre-release build: it has `render_flow_speed`, `set_player_window`, no `render_underwater_fog`, and a different draw path (GPU memexport + D3D tessellator). It is cited only for the origin of the data layout. **MCC wins everywhere.**

---

### B.1 Storage

#### B.1.1 Rule

Water is ordinary **cluster** mesh geometry in `scenario_structure_bsp.render geometry`: a mesh part whose `part flags` has bit 3 **`is water surface`** and whose material (`materials[part.render method index].render method`) is a `shader_water` (`rmw `). Nothing at sbsp level lists water; there is no bounding or "water parameters" block for rendering. The extra per-vertex water data lives beside the mesh.

| What | Where | Evidence |
|---|---|---|
| Water marker | `s_part.flags` bit 3 `_part_is_water_surface` (byte at part+13, mask `0x08`) | `[read]` Ares `geometry/geometry_definitions.h:45-52`; MCC `0x18028250C` (`*(part+13) & 8`); `[tag]` `part_flags` option 3 "is water surface" |
| Material | `structure_bsp.materials[part.render_method_index].render_method` (36-byte element, datum index at +12); part skipped if `NONE` | `[read]` Ares `render/render_water.cpp:1109`; MCC `0x18028250C` |
| Mesh vertex type | must be `world` (asserted); the submit uses vertex type `water` (18) regardless | `[read]` `render_water.cpp:1124-1126`; MCC passes literal `18` |
| Per-mesh vertex buffer slots | `s_mesh.vertex_buffer_indices[6]` = `water_indices`, `[7]` = `water_vertex` (mesh+36, +38) | `[read]` `geometry_definitions.h:24-35,76-93`; MCC `0x18028250C` reads mesh+36 and mesh+38 |
| Per-mesh water starts | `s_mesh.water_indices_start` (block of words, **indexed by part index**) | `[read]` 360 `0x8248f940` (`water_indices_start[part_index]`); `[tag]` below. **Not read by MCC's draw** (see 1.4) |
| Loose-tag source data | `render geometry/per mesh temporary[m]/raw water data[0]/{raw water indices, raw water vertices}` | `[tag]`; `[read]` `geometry_definitions.h:95-103` |
| `raw water vertices` element (36 bytes, `s_raw_water_append`) | `local info` (real_point3d), `water velocity` (real_point3d), `base texcoord` (real_point3d) | `[tag]` `definitions/halo3_mcc/scenario_structure_bsp.json` `raw_water_append_block` |

The opaque structure passes skip water parts: `c_structure_renderer::render_cluster_mesh_part` returns unless `!TEST_BIT(part->flags, _part_is_water_surface)` `[read]` Ares `render/render_structure.cpp:1054`. So a water part is drawn by the water renderer only (no albedo prepass, no static lighting pass, no shadow pass).

Instanced geometry cannot carry rendered water: the water list is built from `render_cluster_parts` only (cluster meshes); instance parts are in a separate `render_instance_parts` array that the water code never walks `[read]` `render_structure.cpp:171-188, 598-626`.

#### B.1.2 Kit confirmation `[tag]`

Counted with `blam-tag-shell inspect --full --json <bsp> 'render geometry/meshes'` over every mesh of each bsp:

| bsp | meshes | meshes with water | water parts | water triangles | water material(s) | `part type` of water parts |
|---|---|---|---|---|---|---|
| `levels\multi\riverworld\riverworld` | 102 | 11 | 11 | 2,607 | `materials[19]` = `rmw levels\multi\riverworld\shaders\riverworld_water_rough` | 3 ×11 |
| `levels\multi\zanzibar\zanzibar` | 376 | 3 | 3 | 1,846 | `materials[43]` | 2 ×3 |
| `levels\solo\010_jungle\010_bsp_050` | 182 | 3 | 4 | 1,000 | `materials[6]`, `[7]` | 3 ×3, 2 ×1 |

Invariants that held on all three (0 exceptions):

- Water parts are **first** in the mesh's `parts` block (part index 0..n-1), although their `index start` lies later in the index list (riverworld mesh 79: part 0 `index start` 3696, `index count` 675, after 3,696 opaque indices).
- `water indices start` count == number of water parts in the mesh; element *i* = running start into `raw water indices` for water part *i* (jungle mesh 175: parts (start 3702, count 342) and (16626, 528) → `water indices start` = `[0, 342]`, `raw water indices` = 870, `raw water vertices` = 192 = 77 + 115).
- Every water mesh is a cluster mesh (riverworld: all 11 are in `clusters[].mesh index` 76..101), vertex type `world`.
- `part type` is **not** a water marker (2 and 3 both occur). Use the flag.
- `raw water indices` run **parallel** to the part's slice of `raw indices`: for corner *k* of the part, mesh vertex = `raw indices[part.index_start + k]`, water vertex = `raw water indices[water_indices_start[part] + k]`. Checked as a bijection (0 conflicts) on riverworld mesh 79 (675 corners, 148 ↔ 148 vertices) and both parts of jungle mesh 175. `budget vertex count` of the part equals its water-vertex count.
- `local info`: `.x` constant per part (riverworld 3.178; jungle 9.016 / 9.465), `.y` varies 0..10 (0 at banks), `.z` = 0. `base texcoord.xy` in 0..1. (Meaning, from the shader: `.x` = texture-space→world scale of the wave displacement, `.y` = water depth; base texcoord = UV of the per-level colour / shape maps. `[read]` `water_shading_fx:351,447,513,1014`.)
- In loose kit tags `render geometry/api resource` is null: there are no built vertex buffers, only the raw blocks.

#### B.1.3 Collecting visible water `[read]`

`c_water_renderer::update_water_part_list` (Ares `render_water.cpp:557-642`; MCC `0x1802814D4`), called once per player view before anything is drawn (`render_player_view.cpp:1406`):

1. `render_water_interaction_on` / `render_water_tessllation_on` latched from the debug globals (Ares also ANDs the performance throttle; the MCC decompile shows a plain copy of one byte each).
2. `c_structure_renderer::update_water_structure_part_list` (`render_structure.cpp:598-626`; MCC `0x18027F6F0`): sorts the frame's visible cluster-part list, then walks it from the current marker's start and appends the position of every part with the water flag to `g_water_render_structure_part_indices[512]`, count in `g_water_render_structure_part_count`. The cluster-part list itself is built by `submit_visibility` from visible clusters and their part bit-vectors (`render_structure.cpp:399-470`) — i.e. water visibility is ordinary cluster/part visibility.
3. `is_water_visible = count > 0` (return value). Also caches camera position, view-projection and its inverse, the ripple-buffer centre, and the underwater state (section 4).

Engine quirk, harmless to a previewer: the list stores the **sorted position**, while `render_cluster_parts` uses the value as a direct index into the unsorted `render_cluster_parts` array (Ares `render_water.cpp:1083-1084`; MCC `0x18028237C` does the same) `[read]`.

`render_cluster_parts(entry_point, mask)` (`render_water.cpp:1067-1099`): for each listed part whose cluster-part flags intersect `lit | shadow_casting`, sets bool `k_is_lightmap_exist` = lightmaps available for that bsp, submits render-method data (cluster reference, cluster cubemap index), then `render_water_part`.

#### B.1.4 What the GPU receives in MCC `[read]`

`render_water_part` (Ares `render_water.cpp:1101-1203`; MCC `0x18028250C`) draws **only** for entry points 4 and 10, with three vertex streams and instancing:

| Stream | Buffer | Stride | Offset (bytes) | Rate `[inferred]` | Content (HLSL `s_vertex_type_water_shading`, `water_fx:188-208`) |
|---|---|---|---|---|---|
| 0 | mesh VB slot 6 | 156 | `part.index_start * 52` | per instance (one triangle) | 3 × { position xyz, texcoord xy, tangent xyz, binormal xyz, lightmap uv } = 39 floats, packed across `POSITION0..7`, `TEXCOORD0..1` |
| 1 | `g_water_tessellation_vertex_buffer` (engine global) | 12 | 0 | per vertex | `bc` (`TEXCOORD2`), float3 barycentric |
| 2 | mesh VB slot 7 | 72 | `part.index_start * 24` | per instance | 3 × { local_info xyz, base_texcoord xyz } = 18 floats, packed across `NORMAL0..4` |

Draw: `DrawIndexedInstanced(675 indices, instances = part.index_count / 3)` with the global 16-bit patch index buffer, triangle list (MCC `0x1802A36C4`). Strides and offsets are literals in both Ares (`:1174-1189`) and MCC. The per-instance / per-vertex split is not read from an input-layout table; it follows from the strides, the draw call and the HLSL struct.

So in MCC each water triangle is drawn as one **instance of a fixed 15-level barycentric patch** (136 vertices, 225 triangles), and the vertex shader interpolates the three corner vertices it receives as instance data. There is no index buffer for the water mesh itself, no memexport, no structured buffer and no D3D11 hull/domain stage.

The patch (built in `initialize`, Ares `:350-430`; MCC `0x180281034`):

- Vertices: rows `i = 0..15`, `v = 0..i`; with `x = i/15`, `y = v/15`: `bc = (1 - x, x - y, y)`. 136 vertices.
- Indices: for level `L = 0..14`, `hi` = first vertex of row L, `lo = hi + L + 1`: triangle `(hi, lo+1, lo)`, then for `t = 0..L-1`: `(hi+t, hi+t+1, lo+t+1)` and `(hi+t+1, lo+t+2, lo+t+1)`. 675 indices.
- Interpolation: `value = v1*bc.z + v2*bc.y + v3*bc.x` (`water_shading_fx:33-44, 221-228`).

**360 for comparison** (March 2007, `0x8248f940`) `[read]`: stream of per-triangle index triples (slot 6: mesh vertex index, water vertex index) + water vertices (slot 7); pass 1 (`water tessellation`, entry 15) memexported three edge levels per triangle into the mesh's `index_buffer_index_tessellation` buffer; pass 2 drew with the Xenon tessellator (`set_tessellation_mode(2)`, max level 15) starting at `water_indices_start[part]`. MCC replaced all of it with the instanced patch.

---

### B.2 Passes in frame order

Entry-point numbers: 1 albedo, 3 static_per_pixel, 4 static_per_vertex, 9 dynamic_light, 10 shadow_generate, 11 shadow_apply, 15 water tessellation (Ares `rasterizer/rasterizer_constants.h:12-33`; `[tag]` enum on `water.render_method_definition`).

| # | Stage | Function | Where called | Target | Shader / entry point | What it does |
|---|---|---|---|---|---|---|
| 0a | Ripple events in | `ripple_check_new`, `ripple_add(n)` | `main_render` before views, if `render_water_enabled && render_water_interaction_on` and a ripple is alive (`main/main_render.cpp:816-833`) | structured buffer `g_ripple_buffer` | none (CPU `Map` + `CopySubresourceRegion`) | Up to 128 game events/tick (`game_interation_event_add`, from water physics, effects, material effects) become 116-byte `s_ripple_particle`s written to one of 3 staging buffers and copied into the ring (2,048 particles, wraps) `[read]` `render_water.cpp:188-194, 691-823` |
| 0b | Ripple simulation | `ripple_update` | same place | `g_ripple_buffer` as UAV (`u0`) | explicit shader `water_ripple`, **compute** `default_cs` | `Dispatch(32,1,1)` × 64 threads = 2,048 particles: grow size, advance pendulum phase, drift, age. Skipped when `game_dt < 1e-5`. `[read]` `render_water.cpp:825-856`; MCC `0x180281ED0`; `water_ripple_hlsl:434-449, 555-565` |
| 1 | Collect | `update_water_part_list` | `c_player_view::render`, first thing after attachments (`render_player_view.cpp:1406`) | — | — | Section 1.3 |
| 2a | Ripple height | `ripple_apply` | `animate_water`, only if water visible **and** interaction on **and** a ripple was added in the last 300 ticks (`:1407-1410`) | `aux_water_interaction_height`, 800×800 `R16G16_FLOAT`, cleared to 0, additive blend, no depth | `water_ripple`, vertex type `ripple` (19), entry `albedo` (`ripple_apply_vs/ps`) | `DrawInstanced(strip, 4 verts, 8192 instances)`: instance/4 = particle, 4 quadrant quads each. VS reads `vs_ripple_buffer` (StructuredBuffer, `t16`). PS samples the ripple pattern array (rasterizer-globals default texture 11): R = signed height, G = foam. `[read]` `render_water.cpp:858-903`; MCC `0x180281F78`; `water_ripple_hlsl:590-715, 781-827`; target format `rasterizer/rasterizer_render_targets.cpp:170` |
| 2b | Ripple slope | `ripple_slope` | right after 2a | `aux_water_interaction_slope`, 800×800 `R8G8B8A8_UNORM`; then RT0 back to accum LDR | `water_ripple`, entry `dynamic_light` (`ripple_slope_vs/ps`), full-screen strip | Reads height (sampler 1, clamp, bilinear). Out: R = height·0.5+0.5, G/B = finite-difference slope (1/800 step)·0.5+0.5, A = foam; faded to (0.5,0.5,0.5,0) at the brim. `[read]` `render_water.cpp:905-940`; MCC inlined in `0x180285378`; `water_ripple_hlsl:829-872`; `render_targets.cpp:171` |
| 3 | (opaque world) | albedo, SSAO, static lighting, lightmap shadows, dynamic lights, `render_first_person(false)` | `render_player_view.cpp:1450-1499` | — | — | Water parts are skipped by all of these (1.1) |
| 4 | Scene copy | `c_player_view::render_water` head | `:1509-1511`, if `is_water_visible || g_is_underwater` | `post_LDR` ← `accum_LDR` | — | Resolve + stretch-rect of the lit scene; depth-stencil switched to the read-only alias; externs `scene ldr texture` and `z target` submitted. `[read]` `:990-1004`; MCC `0x18028443C` |
| 5 | Underwater fog | `render_underwater_fog` | in `render_water` | accum LDR | `water_ripple`, entry `shadow_apply` (`underwater_vs/ps`), full-screen strip | Only if camera underwater. Reads `post_LDR` (s0, bilinear) + depth (s1, point); world position from depth through inverse view-projection; `out = lerp(fog_color, scene, 0.5·saturate(1 − fog(murkiness, distance)))`. `[read]` `render_water.cpp:957-984`; `water_ripple_hlsl:882-923` |
| 6 | Tessellation | `render_tessellation` | in `render_water` | — | render method entry 15 (`water_tessellation_vs/ps`) | **No-op in MCC**: z off, cull off, then `render_cluster_parts(15)`, which submits each part's render method and draws nothing (`render_water_part` draws only for 4 / 10). The PC body of the VS returns a zero position (`water_tessellation_fx:138-154, 180`). `[read]` `render_water.cpp:942-955, 1132-1193`; MCC `0x18028443C`, `0x18028250C` |
| 7 | Shading | `render_shading`, first half | in `render_water` | accum LDR (colour), depth = read-only alias | render method entry **4** `static_per_vertex` = `water_shading_non_tessellation_vs/ps` | The visible water. Cull `cw` above water, `ccw` when the camera is underwater. Instanced patch draw (1.4). `[read]` `render_water.cpp:986-1049`; MCC `0x18028218C` (`sub_18028237C(4)`) |
| 8 | Water depth | `render_shading`, second half | same | writable depth-stencil, colour writes off, z write | render method entry **10** `shadow_generate` = `water_depth_only_vs/ps` | Lays the (displaced) water surface into the depth buffer for what follows. See open question Q2. `[read]` `render_water.cpp:1058-1064`; MCC `sub_18028237C(10)` |
| 9 | (rest) | patchy fog queue, `render_transparents`, `game_engine_render`, `apply_distortions`, `render_first_person(true)`, lens flares | `render_player_view.cpp:1513-1529` | — | — | Transparents and the transparent first-person pass draw **after** water |

Position in `c_player_view::render`, confirmed against MCC `0x180285378`: update list → ripple apply/slope → albedo → lighting → first person (opaque) → **water** → patchy fog → transparents → distortions → first person (transparent) `[read]`.

#### B.2.1 Shading inputs (pass 7)

| Input | Slot (DX11) | Bound by | Notes |
|---|---|---|---|
| `scene_ldr_texture` | PS `t15` (`hlsl_constant_persist_fx:140`) | extern `scene ldr texture` (`water_global` option), submitted in `render_water` | The `post_LDR` copy of the lit scene. `[read]` for the fog pass binding `post_LDR`; for the extern the surface is `[inferred]` |
| `depth_buffer` | PS `t18` (`:144`), read with `Load` | extern `z target` | Scene depth |
| `lightprobe_texture_array` | PS `t13` (`:137`) | extern `lightprobe texture` | Lightmap SH array, only layers 0 and 1 are read |
| `tex_ripple_buffer_slope_height` | PS `t10`, VS `t3` (`water_registers_fx:75-76`) | `render_water_part`, slope surface when interacting, else null | `[read]` `render_water.cpp:1142-1161` |
| `environment_map` (cube) | render-method bitmap | shader tag | Reflection |
| wave arrays, colour, shape, foam maps | render-method bitmaps | shader tag | Section 3 |

**Reflection** is a **static cube map from the shader tag** (`reflection = static`): sampled along `reflect(-incident, normal)` with `z = |z|`; the cube's alpha is an HDR/sun mask (`water_shading_fx:937-957`). Not a planar render, not a ray-marched SSR. The `dynamic` option is a single lookup of the scene copy at `(u, v − 0.2)` (`:958-962`). An option `static_ssr` exists in the definition tag but the kit HLSL has no branch for it (it would yield no reflection); no kit shader selects it.
**Refraction** (`refraction = dynamic`) is **screen-space**: the scene LDR copy sampled at the pixel's own UV plus a slope-driven offset, with scene depth used to (a) reject samples in front of the surface, (b) compute the through-water distance for murk (`:812-871`).

The shader also depth-tests by hand: if scene depth is in front of the fragment it returns the scene colour unchanged (`:669-677`). The comparisons (`depth_water > position.z` = occluded; `depth_refraction < position_ss.z` = behind the surface) mean the depth buffer is **reversed-Z** (near = 1) `[inferred]`; consistent with MCC `set_z_buffer_mode` (`0x180277F90`) choosing a different compare code and negated bias when the bound depth surface has format code 20 `[read]`.

---

### B.3 The render method

#### B.3.1 Definition `[tag]` `tags\shaders\water.render_method_definition`

- Global options: `shaders\water_options\water_global`. Shared shaders: `water_shared_vertex_shaders` (glvs), `water_shared_pixel_shaders` (glps). Flags: `use automatic macros`.
- Vertex types: 1 — `water` (18).
- Entry points: **15 (water tessellation), 3 (static_per_pixel), 4 (static_per_vertex), 5 (static_sh)**, one pass each, no category dependencies.
- HLSL entry-point functions (`water_fx:52-57`): `static_per_pixel_*` = `water_shading_tessellation_*`; `static_per_vertex_*` = `water_shading_non_tessellation_*`; `shadow_generate_*` = `water_depth_only_*`; plus `water_tessellation_vs/ps` (`water_tessellation_fx:108, 223`). On PC both shading vertex entries call the same `get_vertex` + `transform_vertex` and both pixel entries call `water_shading` (`water_shading_fx:1070-1097`), so entries 3 and 4 are the same shader.
- No option names a vertex or pixel function (all `vertex function` / `pixel function` fields are empty). Options are compile-time `category_<name>` values tested with `TEST_CATEGORY_OPTION` inside `transform_vertex` and `water_shading`.

| # | Category | Options (index: name → option tag) | Read in | Parameters the option adds (default) |
|---|---|---|---|---|
| 0 | `waveshape` | 0 `default` → `waveshape_default`; 1 `none`; 2 `bump` → `waveshape_bump` | VS `water_shading_fx:376`; PS `:712, 727` | default: `wave_displacement_array`, `wave_slope_array` (bitmaps), `displacement_range_x/y/z`, `slope_range_x/y`, `wave_height` (1), `wave_height_aux`, `time_warp` (1), `time_warp_aux` (1), `choppiness_forward/backward` (1), `choppiness_side` (0.4), `detail_slope_scale_x/y/z` (10/5/2), `detail_slope_steepness` (0.5), `wave_visual_damping_distance` (4). bump: `bump_map`, `bump_detail_map` (scale 16), `wave_visual_damping_distance` |
| 1 | `watercolor` | 0 `pure` → `watercolor_pure`; 1 `texture` → `watercolor_texture` | PS `:792-799` | `water_color_pure` (colour); `watercolor_texture`, `watercolor_coefficient` (1) |
| 2 | `reflection` | 0 `none`; 1 `static` → `reflection_static`; 2 `dynamic` → `reflection_dynamic`; 3 `static_ssr` → `reflection_static_ssr` | PS `:933-962` | static: `environment_map` (clamp), `reflection_coefficient` (0.4), `sunspot_cut` (0.2), `shadow_intensity_mark` (0.5). dynamic: `reflection_coefficient`. static_ssr adds `ssr_transparency` (1), `ssr_smooth_factor` (5) — unused by kit HLSL |
| 3 | `refraction` | 0 `none`; 1 `dynamic` → `refraction_dynamic` | PS `:807-871` | `refraction_texcoord_shift` (0.03), `water_murkiness` (0.3), `refraction_extinct_distance` (30), `minimal_wave_disturbance` (0.2), `refraction_depth_dominant_ratio` (0) |
| 4 | `bankalpha` | 0 `none`; 1 `depth` → `bankalpha_depth`; 2 `paint` → `bankalpha_paint` | PS `:1002-1022` | `bankalpha_infuence_depth` (0.3); paint: `watercolor_texture` (alpha) |
| 5 | `appearance` | 0 `default` → `appearance_default` | PS `:925-993` | `fresnel_coefficient` (0.0977), `water_diffuse` (colour), `no_dynamic_lights` (bool) |
| 6 | `global_shape` | 0 `none`; 1 `paint` → `globalshape_paint`; 2 `depth` → `globalshape_depth` | VS `:343-353` | `global_shape_texture`; `globalshape_infuence_depth` (1) |
| 7 | `foam` | 0 `none` → `foam_none`; 1 `auto` → `foam_auto`; 2 `paint` → `foam_paint`; 3 `both` → `foam_both` | PS `:880-922` | `foam_texture`, `foam_texture_detail` (default `levels\shared\bitmaps\nature\water\wave_foam`), `foam_height` (0.01), `foam_pow` (2), paint/both: `global_shape_texture` (blue channel) |
| — | global | `water_global` | — | externs: `water_memory_export_addr` (unused on PC), `scene_ldr_texture`, `scene_hdr_texture`, `depth_buffer` (z target), `lightprobe_texture_array` |

Template names are the eight option indices in category order, e.g. `shaders\water_templates\_0_0_1_1_1_0_1_2`. That template `[tag]`: `available entry points` = `0x8038` (3, 4, 5, 15); compiled pixel shaders for 3, 4, 15 only; the shared vertex shader has compiled shaders for vertex type 18 at 3, 4, 5, 15. **Nothing is compiled for entry 10** in kit tags (see Q2).

#### B.3.2 What kit shaders choose `[tag]`

All 28 `*.shader_water` tags in the kit: `reflection` = 1 (static) and `refraction` = 1 (dynamic) in every one; `waveshape` = 0 in 27, 2 (bump) in 1; `watercolor` pure 18 / texture 10; all three `bankalpha`, `global_shape` and all four `foam` options occur.

Two examples (constant values are stored as one-key animated parameters; values below are the function constants):

| Parameter | `riverworld_water_rough` — options `[0,1,1,1,1,0,1,3]` | `zanzibar_water_awesome` — options `[0,0,1,1,2,0,2,3]` |
|---|---|---|
| `wave_displacement_array` | `rasterizer\water\wave_test1\wave_test1_displ_water`, scale 1 × 3 | same bitmap, scale 2.31 × 1.78 |
| `wave_slope_array` | `…\wave_test1_slope_water`, scale 2, translation animated (periods 30 s / 20 s) | same bitmap, scale 0.97 × 1.324 |
| `time_warp` / `time_warp_aux` | animated value, period 0.8 s / 1.2 s (multi-point function, 872-byte blob) | period 2.0 s / 1.8 s |
| `wave_height` / `_aux` | 0.5 / 0.6 | 0.5 / 0.5 |
| `displacement_range_x/y/z` | 0.3 / 0.2 / 0.3 | 0.14 / 0.07 / 0.14 |
| `slope_range_x/y` | 0.5 / 0.4 | 1.39 / 0.84 |
| `choppiness_forward/backward/side` | 1 / 0.5 / 0.4 | 2 / 1 / 0.5 |
| `detail_slope_scale_x/y/z`, `steepness` | 10 / 3 / 3, 0.5 | 8 / 8 / 2, 0.35 |
| `wave_visual_damping_distance` | 8 | 6 |
| `environment_map` | `levels\multi\riverworld\bitmaps\z_cubemap_temp` | `levels\multi\zanzibar\bitmaps\zanzibar_cubemap_beach` |
| `reflection_coefficient`, `sunspot_cut`, `shadow_intensity_mark` | 600, 0.01, 0.5 | 15, 0.01, (default) |
| `fresnel_coefficient` | 0.1 | 0.1 |
| `water_murkiness`, `refraction_texcoord_shift`, `refraction_extinct_distance`, `refraction_depth_dominant_ratio`, `minimal_wave_disturbance` | 3, 0.12, 1000, 0.95, 1 | 200, 0.1, 120, (default), (default) |
| `watercolor_texture` / `water_color_pure` | `riverworld_water_diffuse` (texture option) | colour (pure option); `zanzibar_water_awesome_alpha` for bank alpha paint |
| `global_shape_texture` | `riverworld_water_multipurpose` | `zanzibar_water_awesome_chop` |
| `bankalpha_infuence_depth` / `globalshape_infuence_depth` | 0.22 / 1 | 0.4 / 0.6 |
| `foam_texture`, `foam_texture_detail` | `riverworld_water_foam_dif`, scaled and scrolling | `wave_foam`, scrolling |
| `foam_height`, `foam_pow` | 0.5, (default 2) | 0.4, 2 |
| Stale parameters with no HLSL counterpart | `displacement_texture`, `displacement_min`, `water_color`, `wave_scale` | same, plus `foam_peak_height`, `foam_start_height` |

**Time enters through the tag, not an engine constant**: `time_warp` / `time_warp_aux` are animated `value` parameters with a time period; they are the third (slice) coordinate of the wave arrays. Scrolling comes from animated `translation x/y` on the bitmap transforms.

#### B.3.3 Shading rule summary `[read]` `water_shading_fx`

Vertex (`transform_vertex`, `:331-529`):

1. `incident = Camera_Position − P`, `dist = |incident|`, `mip = max(dist / wave_visual_damping_distance, 1)`.
2. Global shape: `paint` → `global_shape_texture(base_tex.xy, lod mip)`: `.x` = height scale, `.y` = choppiness scale; `depth` → height scale = `saturate(local_info.y / globalshape_infuence_depth)`; else 1.
3. Only if `k_is_water_tessellated` and waveshape `default`: two taps of **`wave_displacement_array`** (2D array used as a looping volume: slice = `frac(time)·layers`, linear blend to the next slice, explicit LOD `mip`), one with `wave_displacement_array_xform` + `time_warp`, one with `wave_slope_array_xform` + `time_warp_aux`. Each: `d·range − range/2`, × `wave_height` (aux: `wave_height_aux`), ÷ `sqrt(xform.x·xform.y)`. Sum; choppiness (`y *= side`, `x *= x<0 ? forward : backward`, each × shape choppiness); × `local_info.x`; `z *= height scale`. Then `P += T·d.x + B·d.y + N·d.z`.
4. If `k_is_water_interaction`: ripple height from the slope buffer damps and adds to `d.z` (max 0.1 wu, reduced in shallow water).
5. Atmospheric fog terms from `compute_scattering(Camera_Position, P)`; clip position = `P · View_Projection`.
6. To the pixel shader: `texcoord.xy`, `mip`; `tangent.w = sqrt(height_scale·wave_height)`, `binormal.w = sqrt(height_scale·wave_height_aux)` (0 unless waveshape default); `position_ws.w = local_info.y` (depth); `base_tex = (base uv, 10·relative height, 10·max height)`; `lm_tex = (lightmap uv, ripple uv)`.
   `B` is negated on input and `N = normalize(T × B)` (`:224, 231-235`); the mesh normal is not used on PC.

Pixel (`water_shading`, `:658-1062`), in order: manual depth test → ripple slope/foam (0 / 0 when not interacting, which makes `ripple_slope_length` = 1) → wave slope (three taps of `wave_slope_array`: main, aux, detail at `xform × detail_slope_scale_xy`, time × `detail_slope_scale_z`, one mip lower; `slope·range − range/2`; weights `tangent.w`, `binormal.w`, `detail_slope_steepness`) or bump-map slope → divide by `max(mip,1)` → normal = `normalize((slope, 1))` in the tangent frame → lightmap intensity (SH DC from lightprobe layers 0/1, or 1 without lightmaps) → water colour → refraction → foam → diffuse (`water_diffuse · saturate(N.z)`, light direction hard-coded +Z) → reflection → dynamic simple lights unless `no_dynamic_lights` → Fresnel `r0 + (1−r0)(1 − saturate(V·N))^2.5` → `lerp(refraction, reflection, fresnel) + diffuse` → bank alpha (blend back to the unrefracted scene near the bank) → foam → atmospheric fog on the non-scene share × `g_exposure.r` → underwater fog → opaque output (alpha 1, blending off).

---

### B.4 Engine-supplied constants

DX11 constant ids are `(cbuffer index << 16) | float4 row`, with the top bits selecting a component for packed scalars (`0x00520001`, `0x40520001`, `0x80520001`, `0xC0520001` are the four bools; the current MCC build ORs `0x08000000` into the bool ids) `[read]` Ares `rasterizer/hlsl/water_registers.fx:9-35`, `rasterizer/dx11/rasterizer_dx11_shader_constants_pc.h:96-120`; MCC literals in `0x18028218C` / `0x18028250C`.

| HLSL name | cbuffer (index) / row | Set by | Value / formula |
|---|---|---|---|
| `k_water_view_depth_constant` | `WaterPS` (82) r0 | `render_shading` | `(−zf/(zf−zn)·zn, zf/(zf−zn), 0, 0)` from `rasterizer_get_z_planes`. **Unused by the DX11 HLSL** (only inside `DX_VERSION == 9` blocks, `water_shading_fx:831-833`) |
| `k_is_lightmap_exist` | `WaterPS` r1.x (bool) | `render_cluster_parts`, per part | lightmap bsp data present for the part's bsp |
| `k_is_water_interaction` | `WaterPS` r1.y | `render_water_part` (not for entry 10) | `render_water_interaction_on && is_active_ripple_exist()` (a ripple added within the last 300 game ticks) |
| `k_is_water_tessellated` | `WaterPS` r1.z | `render_water_part` (not for entry 10) | `render_water_tessllation_on` (default true) — gates vertex displacement |
| `k_is_camera_underwater` | `WaterPS` r1.w | `render_shading` | `scenario_position_underwater(camera position)` |
| `k_vs_tess_camera_position/forward/diagonal` | `WaterTessellationVS` (83) r0..2 | **nobody** | Not set: no `k_vs_water_tess_*` use in Ares `render/` or `rasterizer/` `.cpp` (grep, 0 hits); in MCC no instruction carries the id `0x530002` and the 10 hits for `0x530000` are data bytes (IDA immediate search, whole image). Only the dead tessellation entry reads them |
| `k_vs_camera_position` | `WaterRippleApplyVS` (84) r0 | `ripple_apply` | camera position |
| `k_vs_ripple_pattern_count` | `WaterRippleApplyVS` r1 | `ripple_apply` | array size of the ripple pattern texture (unused by the DX11 path of the VS) |
| `k_ripple_buffer_radius` | `WaterSharedVS` (85) r0 | `ripple_apply`, `render_shading`, `render_water_part` | constant **10.0** world units |
| `k_ripple_buffer_center` | `WaterSharedVS` r1.xy | `ripple_apply`, `render_shading` | `c = −forward.xy / sin(θ)`; `len = |c|`; `c = normalize(c) · min(0.95, 0.95·len)`, where `cos θ = dot(normalize(unproject(1, 1, −0.5) − camera), forward)` (half-diagonal of the frustum). Pushes the 800×800 ripple window ahead of the camera. `[read]` `render_water.cpp:584-612` |
| `k_water_view_xform_inverse` | `WaterSharedPS` (86) r0..3 | `render_shading`, `render_underwater_fog` | inverse of the view-projection built from the view's rasterizer camera (`render_camera_build_projection` + `combine_projection_and_view_matrix`) |
| `k_water_player_view_constant` | `WaterSharedPS` r4 | same | `g_player_window_constants` = `(0, 0, 1, 1)` always in MCC (`main/main_render.cpp:375-387`): UV offset and scale of the player window |
| `k_ps_camera_position` | `WaterSharedPS` r5 | same | camera position |
| `k_ps_underwater_murkiness` | `WaterSharedPS` r6 | same | default **0.8**; overridden by the `sky_atm_parameters` (scenario global atmosphere) underwater block whose name matches the water volume the camera is in |
| `k_ps_underwater_fog_color` | `WaterSharedPS` r7 | same | default **(0.1, 0.2, 0.12)**; same override. `[read]` `render_water.cpp:265-268, 615-639`; MCC `0x1802814D4` (literals `0x3F4CCCCD`, `0x3DCCCCCD`, `0x3E4CCCCD`, `0x3DF5C28F`) |
| `ripple_index_range` | `WaterRippleIndex` (104) | `ripple_update` | `(0, 2048)` |
| `k_vs_ripple_real_frametime_ratio` | `WaterRippleUpdateVS` (105) | `ripple_update` | `game_dt · 30.30303` (MCC: `dt / 0.033`) |
| `cs_ripple_buffer` (`u0`), `vs_ripple_buffer` (`t16`) | — | `ripple_update`, `ripple_apply`/`ripple_slope` | the 2,048 × 116-byte particle buffer |

Supplied by the common render-method path, not by the water code: `View_Projection`, `Camera_Position` (cbuffer `ViewVS`, `hlsl_constant_persist_fx:19, 36`), atmosphere constants for `compute_scattering`, `g_exposure`, simple-light list, `p_lightmap_compress_constant_0`, and every tag parameter (including time via `time_warp`).

State for pass 7: z test on, no depth write effective (read-only depth alias; Ares passes `_z_buffer_mode_read`, MCC passes mode 0 = write, moot on a read-only view), cull `cw` / `ccw` underwater, all colour channels, optional wireframe debug `[read]`.

---

### B.5 Structured buffers and compute in the water HLSL

| File:line | What | Used by |
|---|---|---|
| `global_cbuffer_fx:77-78` | macros: `STRUCTURED_BUFFER` → `StructuredBuffer<T> name : register(tN)`; `RW_STRUCTURED_BUFFER` → `RWStructuredBuffer<T> name : register(uN)` | — |
| `water_registers_fx:124` | `RW_STRUCTURED_BUFFER(cs_ripple_buffer, …, s_ripple, 0)` — **declaration** | — |
| `water_registers_fx:125` | `STRUCTURED_BUFFER(vs_ripple_buffer, …, s_ripple, 16)` — **declaration** | — |
| `water_ripple_hlsl:16` | `//@compute_shader` (DX11 only) | build directive |
| `water_ripple_hlsl:555-565` | `[numthreads(64,1,1)] ripple_update_cs` reads and writes `cs_ripple_buffer[index]` | explicit shader `water_ripple`, entry `default` (compute) |
| `water_ripple_hlsl:602-603` | `ripple_apply_vs` reads `vs_ripple_buffer[instance_id / 4]` | explicit shader `water_ripple`, entry `albedo` |

Checked by `grep` for `cs_ripple_buffer|vs_ripple_buffer|StructuredBuffer|STRUCTURED_BUFFER` over `water_fx`, `water_shading_fx`, `water_tessellation_fx`, `water_interaction_hlsl`: **0 hits** in each. Across the whole extracted HLSL set, the only water files matching are `water_ripple_hlsl` and `water_registers_fx`.

Consequences:

- **No render-method water entry point touches a structured buffer or compute**: `water_tessellation_vs/ps`, `static_per_pixel_*`, `static_per_vertex_*`, `shadow_generate_*`. They meet ripples only as an ordinary 2D texture (`tex_ripple_buffer_slope_height`, `water_shading_fx:462, 691`), and only when `k_is_water_interaction`.
- The translator trips because `water_fx:27` includes `water_registers.fx`, whose DX11 branch **declares** both buffers (and includes `ripple.fx` for `s_ripple`) in every water translation unit. The two declarations at `water_registers_fx:124-125` are dead for `water.fx` and can be dropped or stubbed for that file.
- Of the `water_ripple` entries, `ripple_slope` (`dynamic_light`) and `underwater` (`shadow_apply`) use neither buffer; `ripple_apply` reads the StructuredBuffer; only `ripple_update` needs compute + `RWStructuredBuffer`.
- "memexport" survives only in Xbox-only branches (`#ifndef pc` / `asm`), e.g. `water_tessellation_fx:183-213`, `water_ripple_hlsl:380-408, 514-530`.

---

### B.6 Faithful minimum for a static surface

#### B.6.1 Does the shading vertex shader need tessellation output?

**No.** In MCC nothing is produced by the tessellation pass (pass 6 draws nothing), and the shading VS reads only vertex streams. What it needs is the per-triangle packing of section 1.4 — or, simpler, the plain per-vertex form that the same source already contains:

- `water_fx:186` defines `PC_WATER_TESSELLATION` under `#ifdef pc`. With that symbol **undefined**, `s_vertex_type_water_shading` becomes plain per-vertex inputs — `position` (POSITION0), `texcoord` (TEXCOORD0), `normal`, `tangent`, `binormal`, `lm_tex` (TEXCOORD1), `local_info` (POSITION1), `base_texcoord` (POSITION3) (`water_fx:210-219`) — and `get_vertex` copies them through (`water_shading_fx:176-186`). `transform_vertex` and `water_shading` are unchanged.
- Geometrically, the engine's patch with displacement off is the base triangle: every patch vertex is a barycentric blend of the three corners, so drawing the base triangle with per-vertex attributes gives the same surface. The one difference is that the engine normalises T and B (and derives N) at 136 points per triangle before rasterising, where the plain path interpolates per pixel from 3; on flat water these coincide.

Vertex data from loose tags, per corner *k* of a water part: mesh attributes from `raw vertices[raw indices[part.index_start + k]]` (position, texcoord, tangent, binormal; normal optional), `local_info` and `base_texcoord` from `raw water vertices[raw water indices[water_indices_start[part_index] + k]]`, lightmap UV from the same source the opaque structure path uses.

#### B.6.2 The subset

| Item | Minimum | Engine behaviour dropped |
|---|---|---|
| Entry point | `static_per_vertex` (4) VS + PS only | Entry 15 (no-op in MCC anyway); entry 3 (same shader, never drawn); entry 10 depth pass — later transparents will not be occluded by, or depth-fade against, the water surface |
| Vertex path | Plain per-vertex (`PC_WATER_TESSELLATION` undefined), base triangles, indexed or soup | The 15-level patch. Needed only for displacement |
| `k_is_water_tessellated` | `false` | Vertex displacement by `wave_displacement_array` (the moving wave silhouette, choppiness, global-shape height) and the relative-height output, so `foam = auto` yields 0 and `both` degrades to `paint`. All normal detail remains: slopes are per-pixel from `wave_slope_array`. This is exactly the engine with `render_water_tessellated` off |
| `k_is_water_interaction` | `false`; ripple texture unbound | All of passes 0a–2b: splashes, wakes, ripple foam. In the engine this is also the state whenever no ripple was added in the last 300 ticks, so calm water is exact |
| `k_is_camera_underwater` | `false`; cull `cw`; skip pass 5 | Underwater view (fog pass, flipped Fresnel normal, back-face draw, depth forced to 0) |
| `k_is_lightmap_exist` | real value if the previewer has the lightprobe array bound for structure; else `false` | With `false`, `lightmap_intensity` = 1: no baked shadow on water colour/diffuse/foam, and the reflection's sun term uses full sun (`sun_scale = dot(saturate(1 − shadow_intensity_mark))`) |
| `scene_ldr_texture` | copy of the lit colour target taken after opaque world, before water (pass 4) | Nothing if copied. If a constant is substituted: no refraction, and bank-alpha edges show that constant instead of the shore |
| `depth_buffer` | scene depth as a texture, fetched by pixel (`Load` → `texelFetch`), same depth convention as the projection used for `k_water_view_xform_inverse` | Nothing if bound. Without it: no murk by depth, no shore fade, no refraction rejection |
| `k_water_view_xform_inverse`, `k_ps_camera_position` | inverse view-projection, camera position | — |
| `k_water_player_view_constant` | `(0,0,1,1)` | Nothing (the engine value in MCC) |
| `k_water_view_depth_constant`, tess camera constants, underwater murk/colour | any | Nothing (unused by this path / gated off) |
| `time_warp`, `time_warp_aux`, bitmap translations | evaluate the tag's animated parameters against time; or freeze | Frozen time = frozen wave normals and foam scroll (a still frame of the real surface) |
| Atmosphere (`compute_scattering`) | the same constants the opaque world gets; or extinction 1 / inscatter 0 | Without it: water is not fogged with distance while the terrain around it is |
| Simple dynamic lights | zero lights (or honour `no_dynamic_lights`) | Dynamic light diffuse/specular on water |
| `g_exposure.r` | same exposure as the opaque world | — |
| Blend / depth state | opaque write, depth test on, depth write off | — |

Translator-side requirements for this subset: drop `water_registers_fx:124-125` (5); `Texture2DArray` sampling with explicit slice maths (`convert_3d_texture_coord_to_array_texture`, `global_texture_sampling_fx:287-294`, uses `GetDimensions` → `textureSize`); `Load` on the depth and scene textures; a cube sampler; vertex texture fetch: the wave-array and ripple reads in the VS sit inside the `k_is_water_tessellated` / `k_is_water_interaction` branches and disappear, but **`global_shape = paint` still needs one**: it samples `global_shape_texture` with explicit LOD in the VS regardless of those flags (`water_shading_fx:343-348`), and its red channel feeds the per-pixel slope weights through `tangent.w` / `binormal.w` (`:510-511`), not just displacement. 13 of the 28 kit shaders use `paint`. Substituting 1 there would make painted-calm areas as rough as the rest.

#### B.6.3 Next step up (if displacement is wanted later)

Emulate the patch, no engine pass needed: per source triangle emit the 136 `bc` vertices / 225 triangles of section 1.4 (CPU expansion, or instancing with the 39 + 18 floats as instance attributes — 16 attribute slots in total with `bc`, the GL 4.1 guaranteed minimum), set `k_is_water_tessellated = true`, and allow `textureLod` on `wave_displacement_array` in the vertex shader. Per-vertex layout the VS expects per instance: `v1{pos3, uv2, tan3, bin3, lm2}, v2{…}, v3{…}` then `v1{local_info3, base_tex3}, v2{…}, v3{…}`; weights `v1·bc.z + v2·bc.y + v3·bc.x`.

---

### B.7 Open questions

| # | Question | What was tried |
|---|---|---|
| Q1 | **Contents of MCC vertex buffers 6 / 7 in a built map.** The draw offsets streams 0 and 2 by `part.index_start × 52` and `× 24` bytes, i.e. by the part's position in the *mesh* index list, not by `water_indices_start`. Either the buffers span every triangle of the mesh up to the water part, or the cache builder rewrites `index_start` for water parts. | Read both Ares (`render_water.cpp:1184-1186`) and MCC (`0x18028250C`): same literals. Kit tags have no built buffers (`api resource` null) and there is no `.map` under `~/Halo/halo3_mcc/maps` to inspect; the buffer builder is in `tool.exe`, whose database was not among the two I was allowed to use. Irrelevant to a previewer that builds from the raw blocks (6.1) |
| Q2 | **Is the depth-only pass (entry 10) live?** The engine requests `shadow_generate` (10) and the kit HLSL maps `water_depth_only_*` to `shadow_generate_*`, but the kit definition tag lists entry **5** (`static_sh`) instead, and kit templates / shared shaders contain no compiled shader for 10 (a vertex shader exists for 5, with no pixel shader). With kit-built tags the submit for 10 presumably fails and the pass draws nothing `[inferred]`. Shipped maps may differ. | Tag inspection of `water.render_method_definition`, `water_templates\_0_0_1_1_1_0_1_2.{render_method_template,pixel_shader}`, `water_shared_vertex_shaders`. Did not read `render_method_submit`'s failure path or disassemble the entry-5 bytecode |
| Q3 | **MCC-only depth clear.** Current `halo3.dll` calls `ClearDepthStencilView(current DSV, D3D11_CLEAR_DEPTH, 0.0, 0)` immediately after binding the read-only depth alias in `render_water` (`0x180284462-0x180284487`, vtable slot 53); Ares has no such call, and Ares's surface table makes that surface a read-only alias of the main depth (`rasterizer_render_targets.cpp:128-129`). Whether the clear takes effect (which would leave all occlusion to the shader's manual depth test) or is rejected for a read-only view was not determined. Either way the visible rule is the same: water is hidden where the scene is nearer. | Disassembly of the call site; `set_depth_stencil_surface` (`0x18027632C`). Did not read the DSV creation flags or the `z target` extern binder |
| Q4 | `g_accum_LDR_hack` is set for the duration of `render_shading` (Ares `:990-1007`; MCC byte set/cleared in `0x18028218C`). Its effect on render-target selection / `convert_to_render_target` was not traced. | Read only the set/clear |
| Q5 | The extern → surface mapping for `scene ldr texture` (assumed `post_LDR`, the surface the fog pass binds explicitly) and extern numbering (MCC submits externs 46 and 3; Ares's enum places `scene_ldr_texture` at 45). | Read call sites only, not `render_method_submit_single_extern` |
| Q6 | Depth convention: reversed-Z is inferred from two shader comparisons and the z-mode function; it must agree with the projection section of this spec. | `water_shading_fx:669-677, 836-839`; MCC `0x180277F90` |
| Q7 | The animated-function blobs for `time_warp` (type byte 8, 872 bytes) were not decoded; the exact slice-vs-time curve is whatever the render-method animation evaluator returns. | Dumped blob headers with `extract-data` only |
| Q8 | `water velocity` in `raw water vertices` has no consumer in the MCC shading input (the 72-byte stream carries only `local_info` and `base_texcoord`); likely a leftover of the 360 `render_flow_speed` path. | HLSL input struct and stream strides; did not search other engine systems |

---

## 9. Structure-attached visuals

*Part E. Section numbers inside this part are local: a reference such as "section 1.4" or "§1.3" below means E.1.4 / E.1.3.*

**Editor's notes on this part (from the main pass):**

- (1) Open question E.8.7 is closed: the instanced-geometry cubemap path was read in the current dll — `render_instance_mesh_part` `0x1802807EC` passes the word at instance + 0x70 (`cubemap 0 bitmap index`) for both slots with cluster reference `{bsp, 0}` and blend `1.0`, as in Ares.
- (2) Open question E.8.1(b) is closed for clusters: the cache build's `structure_bsp_build_cubemaps_from_scenario` was read in MCC `tool.exe` (`0x140AB84B0`); the rule is in §11. The writer of the instance `cubemap 0 bitmap index` was not found.
- (3) Open question E.8.2, partly: `c_decal_system` postprocess is MCC `tool.exe` `0x140A878A0` `[read]`: `runtime max radius` = max over decals of `radius.max × max(runtime bitmap aspect, 1)`; at cache build a `distance fade range` of (0, 0) becomes **(10, 15)** (static defaults at `0x14176B9EC/F0`) and `end = max(end, start + 0.0001)`. The writer of the per-decal `runtime pass` / flags / `runtime specular_multiplier` / `runtime bitmap aspect` was not found (two candidate functions would not decompile), so the option mapping in E.1.6 stays inferred.


Scope: scenario decals, cubemaps, structure seams, wind, level weather, lens flares/sun, plus a list of scenario lights / light volumes / cinematic lighting / structure_design / decorators.

**Evidence tags.** `[read A]` = Ares source (`/Users/camden/Source/MonkeyNuts/Ares/source/`, file:line). `[read M]` = decompiled in `halo3.dll.i64` (current MCC, stripped; function found by the method stated). `[read X]` = `halo3_cache_debug.xex` (March 2007, symbols). `[tag]` = kit tag/definition. `[hlsl]` = kit HLSL extract (`r1-h3/hlsl/<file>`). `[inferred]` = not read anywhere.

**The one finding that shapes the plan:** several inputs the game reads are *not present in kit tags*; they are written by the cache build (tool), and the functions that build them are empty or absent in both game binaries. Kit sbsp tags have `runtime decals` = 0, every `clusters[].cluster cubemaps` = 0, every instance `cubemap 0/1 bitmap index` = 0, `atmosphere palette` = 0; kit `decal_system` tags have all `runtime *` fields = 0. The previewer has to derive these itself (rules in each section; the unknown ones are in §8).

MCC function map used below (all `halo3.dll.i64`):

| Function | Address | How identified |
|---|---|---|
| `c_player_view::render` | `sub_180285378` | sole caller of the two below; call order matches Ares |
| `c_player_view::render_albedo` / `render_static_lighting` | `sub_180284D34` / `sub_180284A08` | call sequence position |
| `c_player_view::render_lens_flares` / `submit_occlusion_tests` | `sub_180283438` / `sub_180285C50` | callers of the lens flare functions |
| `c_decal_system::submit_all` / `render_all` | `sub_1801C0DEC` / `sub_1801C1004` | called from render / from render_static_lighting + `sub_180284C94` (render_albedo_decals) |
| `c_decal::render`, `c_decal_system::get_distance_fade` | `sub_1801C23C4`, `sub_1801C1B54` | callees of render_all |
| `c_decal_system::add_cluster_to_pvs` (with `place` inlined), `create_at_index` | `sub_1801C011C`, `sub_1801C0380` | decompiled / call shape |
| `lens_flares_create`, `lens_flares_render`, `lens_flares_submit_occlusions`, `lens_flare_render_internal`, `lens_flare_evaluate_parameters` | `sub_18029678C`, `sub_1802965C4`, `sub_180296430`, `sub_180296A74`, `sub_180297CE8` | hash constants 3307/3/337, `'lens'` immediates, xrefs to the flare table `0x180A7E0A0` |
| `c_dynamic_cubemap_sample::get_cluster_cubemap_index`, `search_for_cubemap_sample_in_cluster` | `sub_1802B6B5C`, `sub_1802B6BC8` | scan for cluster stride `0x118` + offset `0x10C` + `+0Eh` |

---

### E.1 Scenario decals

#### E.1.1 Storage

| Where | Block / field | Layout | Evidence |
|---|---|---|---|
| scenario | `decal palette[]` | `reference` → `decs` (decal_system), 16 bytes | [tag] scenario.json `scenario_decal_palette_block` |
| scenario | `decals[]` (36 bytes, max 65536) | `decal palette index` (short), `editing bound to bsp` (char, editor only; `NONE` in guardian), `rotation` (quaternion), `position`, `scale` | [tag] guardian: 237 decals, 8 palette; 010_jungle: 490 / 60 |
| scenario resource | `resources\<name>.scenario_decals_resource` (`palette`, `decals`) | editor split copy of the same two blocks (guardian: 8 / 237) | [tag] |
| sbsp | `runtime decals[]` (36 bytes, max 6144) | `decal palette index`, `rotation`, `position`, `scale` | [tag] scenario_structure_bsp.json |
| sbsp cluster | `runtime first decal index`, `runtime decal cound` (shorts at cluster +42 / +44) | range into `runtime decals` | [tag]; offsets [read M] `sub_1801C011C` |
| decs | root: `flags`, `max overlapping`, `overlapping threshold`, `distance fade range`, `decals[]` (max 16), `runtime max radius` | 36 bytes | [tag] decal_system.json; [read A] `effects/decal_definitions.h:79-128` |
| decs `decals[]` | `decal name`, `flags` (all runtime), embedded render method (`rmdf shaders\decal`, options, parameters, postprocess), `radius` bounds, `decay time` bounds, `lifespan` bounds, `clamp angle`, `cull angle`, `runtime pass`, `runtime specular_multiplier`, `runtime bitmap aspect` | 116 bytes | [tag]; [read A] `decal_definitions.h:16-76` |

The game reads **only the sbsp copy** (`structure->runtime_decals` through the cluster range) and the scenario palette. In the kit the sbsp copy is empty (guardian and all 13 010_jungle BSPs: `runtime decals` = 0, every cluster range = -1/0) `[tag]`, so the cache build copies scenario `decals` into the sbsp/cluster that contains each position `[inferred]`. `structure_decals_*` in the game are empty stubs `[read A] structures/structure_runtime_decals.cpp`.

#### E.1.2 When a placement becomes a decal

| Step | Rule | Evidence |
|---|---|---|
| Trigger | Not at map load. `frame_advance_all` compares the game cluster PVS with the last one; each newly active cluster gets `add_cluster_to_pvs`, each deactivated one `remove_cluster_from_pvs` (destroys preplaced systems whose `m_cluster_refs[0]` is that cluster). BSP unload destroys all preplaced systems of that BSP. | [read A] `effects/decals.cpp:2574-2582, 2289-2361, 2381-2396, 2202-2223` |
| Per cluster | for each runtime decal in the cluster range: `decs = scenario.decal_palette[palette_index]`; skip if `NONE`; `place(decs, orientation)` | [read A] `decals.cpp:2363-2379`; [read M] `sub_1801C011C` |
| Orientation | `M = matrix3x3_from_quaternion(rotation)`; projection **forward = -M.up**, projection **up = -M.forward**; origin = `position`. **`scale` is not read.** | [read A] `decals.cpp:2409-2420`; [read M] `sub_1801C011C` (only quaternion at +4 and point at +0x14 are used) |
| System setup | forward normalised; `left = up x forward`, `up = forward x left`; optional random rotation about forward (0..2pi), random u/v mirror (decs flags); preplaced flag set | [read A] `decals.cpp:2443-2494` |
| Limits | 448 preplaced + 256 runtime systems (Ares). Current MCC per-pass preplaced draw list is 700 entries, runtime 256. | [read A] `decals.cpp:165-174`; [read M] `sub_1801C1004` (`700 * pass` stride) |

For a previewer there is no reason to stream by PVS: create every scenario decal once per loaded BSP set `[inferred]`. The cluster bucket only decides *when* the game builds it.

#### E.1.3 Geometry generation (collision surfaces, not a clipped box)

| Stage | Rule | Evidence |
|---|---|---|
| Primary hit | Ray from `origin - 0.01*forward`, direction `forward`, length 1.0 wu, against structure + instanced geometry (flags can drop either: "don't collide with structure/instances"), ignoring invisible surfaces. Must hit structure or instanced geometry, on a *decalable* collision surface: not two-sided / invisible / breakable / invalid / conveyor, material != NONE; instanced geometry with a render bsp is not decalable. No hit → the decal is dropped ("Couldn't get a collision for preplaced decal"). | [read A] `decals.cpp:2763-2797, 1323-1355, 1357-1378` |
| Overlap limit | if `max overlapping > 0`: count systems of the same decs within `2*radius_max - overlapping threshold` of the hit; reject at the limit | [read A] `decals.cpp:2889-2914` |
| Centre / clusters | centre = hit point; `m_cluster_refs[0]` = hit cluster; up to 4 clusters within `max(radius_max, radius_max*0.5)` | [read A] `decals.cpp:2796-2808` |
| Secondary hits | unless "use primary collision only", "force quad" or "force planar": every other instanced-geometry instance intersecting a cylinder (radius = height = `runtime max radius`) is ray-tested along the primary normal; a primary hit on an instance also tests the structure behind it. Max 16 collisions → 16 fragments. | [read A] `decals.cpp:2809-2883` |
| Fragment seed | start surface = the hit collision surface (bsp or instance-definition collision bsp; instance fragments work in instance-local space and are transformed out by `world_transform`) | [read A] `decals.cpp:3603-3691` |
| Surface walk | for each surface in the work list (max 128): emit **all vertices of the whole collision polygon**; `uv = (local.y / (2*scale.i) + 0.5, local.z / (2*scale.j) + 0.5)` where `local` = vertex in projection space. For each polygon edge whose uv segment crosses the unit tile, add the surface on the other side of the edge (across a BSP seam via `structure_seams_connected_edge_get`) if decalable, same global material if "restrict to single material", same plane if "force planar". | [read A] `decals.cpp:3480-3601, 1700-1785, 3918-3956` |
| Fold | projection for a neighbour: reject if `-dot(forward, n) < cos(cull angle)`; if `< cos(clamp angle)` rotate the projection about the shared edge so the angle equals the clamp angle | [read A] `decals.cpp:1906-1968` |
| Indices | per polygon a strip that zig-zags the fan: `v0, v0, v1, v(n-1), v2, v(n-2) ..., last, last` (degenerate joins) | [read A] `decals.cpp:3542-3552` |
| Weld / smooth | vertices with the same collision vertex and uv within 0.02 are merged; normal and binormal averaged | [read A] `decals.cpp:3724-3773, 990` |
| Floating quad | exactly one collision and no edge crossed the unit tile (or "force quad"): 4 vertices on the collision plane at `(+-scale.i, +-scale.j)` in projection space, pushed 0.001 wu along the plane normal; drawn as a 2-triangle strip from memory | [read A] `decals.cpp:3439-3478, 3678-3684, 946` |
| Size | `scale.j = random(radius.min, radius.max)`, `scale.i = scale.j * runtime bitmap aspect` (half-extents) | [read A] `decals.cpp:3048-3049` |
| Sprite | if `has_sprite`: random sequence then random sprite of the base map → `sprite = (x0, y0, width, height)`; else `(0,0,1,1)` | [read A] `decals.cpp:3355-3396, 3054-3055` |
| Caps | 1024 working vertices and 1024 indices per decal; preplaced pools 10240 vertices / 40960 indices | [read A] `decals.cpp:853-859, 168-169` |

Nothing is clipped on the CPU. Whole collision polygons are drawn and the pixel shader discards outside the unit square: `clip(float4(uv, 1 - uv))` `[hlsl] decal_fx default_ps`; the render-method option also sets a black border address mode for blend modes where that suffices (comment at `BLACK_BORDER_INSUFFICIENT`).

#### E.1.4 Vertex format

`rasterizer_vertex_world`, 44 bytes: `position` float3, `texcoord` float2, `normal`, `tangent`, `binormal` each SHORTN4 `[read A] decals.cpp:184, 3398-3405`; stride `0x2C` `[read M] sub_1801C23C4`. Vertex type = `world` when `bump_modulate`, else `flat_world` (same buffer, tangent frame ignored) `[read A] decals.cpp:3264`; `[read M]` (`4 * ((flags & 2) == 0)`). Positions are world space; the tangent frame is written only when bump-modulating or z-biasing `[read A] decals.cpp:3800-3818`.

#### E.1.5 The two passes

| | `_pass_post_albedo` (0, "pre-lighting") | `_pass_post_static_lighting` (1, "post-lighting") |
|---|---|---|
| Selected by | decs `runtime pass` (decal +0x68) | same |
| Called from | `render_albedo` → `render_albedo_decals(true,true)`, after object, structure and sky albedo | end of `render_static_lighting`, after object, structure and sky static lighting |
| Targets | RT0 albedo, RT1 = normal surface | accum (LDR/HDR), colour write RGB |
| Evidence | [read A] `render/views/render_player_view.cpp:1291, 1229-1249`; `decals.cpp:2640-2643` | [read A] `render_player_view.cpp:1211`; `decals.cpp:2644-2647` |

Common state `[read A] decals.cpp:2632-2661`; `[read M] sub_1801C1004`: z-buffer mode `decals` (enum 6), cull off, stencil mode `decals` (enum 10), high-quality blend on; draw order = preplaced list then runtime list, each in submit order. Blend mode comes from the render method (`blend_mode` option → postprocess `blend mode`) via `render_method_submit`.

Per decal `[read A] decals.cpp:3244-3353`; `[read M] sub_1801C23C4`:

| Case | State |
|---|---|
| albedo pass, `specular_modulate` | RT0 write RGBA; separate alpha blend "to constant" with blend factor alpha = `runtime specular_multiplier` (scales the albedo target's alpha) |
| albedo pass, no specular | RT0 write RGB only |
| albedo pass, `bump_modulate` | draw 1: RT1 writes off. Draw 2: RT0 off, RT1 all, blend = alpha blend; then the method's blend mode is restored |
| always | RT2 writes off during the draw |
| constants | `fade` = `clamp((lifespan - age)/decay, 0, 1) * distance_fade`; `sprite` = corner.xy, size.xy; `pixel_kill_enabled` = 1 |

`distance_fade = clamp((fade_end - k*distance(centre, camera)) / (fade_end - fade_start), 0, 1)`, `k = 1 / performance_throttle.decal_fade_distance_scale` `[read A] decal_definitions.inl get_distance_fade, decals.cpp:2931-2937`; `[read M] sub_1801C1B54`.

Submit (`submit_all`, before `render_albedo`, `render_player_view.cpp:1445`): a system is submitted if any of its 4 cluster refs is visible in the camera visibility collection, and each decal only if `fade > 0` `[read A] decals.cpp:2701-2730, 3197-3227`.

Animated shader parameters get input `age / lifespan` (or the holiday function) `[read A] decals.cpp:3089-3100`. Preplaced decals are never aged (`frame_advance` runs for runtime systems only, `decals.cpp:2592`).

#### E.1.6 Shader and constants

`[hlsl] decal_fx`, entry points `default_vs` / `default_ps`. Categories (kit `shaders\decal.render_method_definition`, `[tag]`):

| Category | Options (index) | Effect in `decal_fx` |
|---|---|---|
| albedo | diffuse_only 0, palettized 1, palettized_plus_alpha 2, diffuse_plus_alpha 3, emblem_change_color 4, change_color 5, diffuse_plus_alpha_mask 6, palettized_plus_alpha_mask 7, vector_alpha 8, vector_alpha_drop_shadow 9 | `sample_diffuse` |
| blend_mode | opaque 0, additive 1, multiply 2, alpha_blend 3, double_multiply 4, maximum 5, multiply_add 6, add_src_times_dstalpha 7, add_src_times_srcalpha 8, inv_alpha_blend 9, pre_multiplied_alpha 10 | `fade_out` (additive: `rgb *= fade`; multiply: `lerp(1, rgb, fade)`; double_multiply: `lerp(0.5, rgb, fade)`; pre-multiplied: `rgb *= a * fade`) |
| render_pass | pre_lighting 0, post_lighting 1, transparent 2 | `RENDER_TARGET_TYPE`: post_lighting → accum output + exposure; else albedo (+normal when bump_mapping != leave) |
| specular | leave 0, modulate 1 | alpha kept for the specular mask |
| bump_mapping | leave 0, standard 1, standard_mask 2 | `sample_bump`; selects flat vs full vertex |
| tinting | none 0, unmodulated 1, partially_modulated 2, fully_modulated 3 | `tint_and_modulate` |

`default_vs`: `texcoord.xy` = raw uv (for the kill), `texcoord.zw = (uv * sprite.zw + sprite.xy) * (u_tiles, v_tiles)`.

| Constant | DX9 register | Evidence |
|---|---|---|
| `sprite` (float4, VS) | c228 | [hlsl] `decal_registers_h`; MCC id 1245184 [read M] |
| `pixel_kill_enabled` (bool, VS) | b2 | [hlsl]; MCC id 135462913 [read M] |
| `fade` (float, PS) | c32 | [hlsl]; MCC id 1310720 [read M] |

Kit corpus, 966 `decal_system` tags / 1021 decals `[tag]` (script `r1-h3/e/decs.py`): render_pass option 0 in 935, 1 in 75, 2 in none; blend_mode alpha_blend 599, multiply 242, double_multiply 68, pre_multiplied_alpha 46, additive 26, add_src_times_srcalpha 23; specular modulate 377; bump standard 393; **every** decal has `runtime pass` = 0, `runtime specular_multiplier` = 0, `runtime bitmap aspect` = 0, `flags` = 0, including the 75 post_lighting ones. The runtime fields are therefore written at cache build, and the mapping below is `[inferred]` from option names and the field meanings: `runtime pass` = render_pass option; `specular_modulate` flag = specular option 1; `bump_modulate` flag = bump_mapping != leave; `bitmap aspect` = base map width/height; `has_sprite` = base map has sequences.

#### E.1.7 Minimum faithful draw

1. For each scenario `decals[i]` with a valid palette entry: forward = -up axis, up = -forward axis of the quaternion; ray 1 wu; take the hit collision surface (structure or instance).
2. Build the surface-walk mesh (§1.3) with half-extents `radius * (aspect, 1)`; a single-surface result may be the 4-vertex quad offset 0.001.
3. Derive pass/flags from the options; translate `decal_fx` for that option set.
4. Draw depth-tested, no depth write, no cull, with the method's blend mode: pass 0 into albedo (+ normal second draw when bump) after opaque albedo; pass 1 into the lit colour after static lighting. `fade` = 1, `sprite` = (0,0,1,1) unless the bitmap has sequences, `pixel_kill_enabled` = true.

Skipping the fold/clamp walk and drawing only the hit polygon is the first thing a reader will notice missing on curved or stepped surfaces.

---

### E.2 Cubemaps

#### E.2.1 Storage

| Where | Field | Evidence |
|---|---|---|
| scenario `cubemaps[]` (16 bytes, max 1024) | `cubemap position`, `cubemap resolution` (enum 16/32/64/128/256) | [tag] scenario.json; [read A] `scenario/scenario_cubemap_definitions.h:14-23` |
| scenario `structure bsps[].cubemap bitmap group reference` | one `bitm` per BSP, named `<scenario>_<bsp>_cubemaps` | [tag]; [read A] `scenario/scenario_definitions.h:367` |
| that bitmap | `bitmaps[]`, each `type` = cube map, `format` = dxt5, size = the placement's resolution | [tag] guardian: 26 bitmaps (1x128, 25x32); 010_jungle: 10 BSPs with 13/25/6/14/12/14/8/10/4/37 = 143 bitmaps for 144 placements, 3 BSPs with no reference |
| sbsp `clusters[].cluster cubemaps[]` (16 bytes, max 32) | `cubemap position`, `scenario cubemap index`, `cubemap bitmap index` | [tag]; [read A] `scenario_cubemap_definitions.h:30-36`; cluster +0x10C [read M] |
| sbsp `instanced geometry instances[]` | `cubemap 0 bitmap index`, `cubemap 1 bitmap index`, `cubemap blend factor` (+0x70/+0x72/+0x74) | [tag]; [read A] `structures/instanced_geometry_definitions.h:70-72` |
| rasterizer_globals `default bitmaps[2]` | `shaders\default_bitmaps\bitmaps\default_dynamic_cube_map` (`_default_cube_texture` = 2) | [tag]; [read A] `rasterizer/rasterizer_global_definitions.h:35` |

Guardian: bitmap `i` has the resolution of scenario cubemap `i` for all 26 `[tag]`, consistent with "bitmap index = order of the scenario cubemaps that fall in that BSP" `[inferred]`. Kit sbsp tags carry no cluster lists and zeroed instance indices; `structure_bsp_build_cubemaps_from_scenario` is an empty function in the game `[read A] scenario/scenario_cubemap_definitions.cpp:68`, `[read X] 0x82aa8008`.

Face layout: one cube texture per bitmap; Bungie face `f` loads into D3D face `face_D3D_mapping_table[f]` = `{0,2,1,3,4,5}` `[read A] cubemaps/cubemap.cpp:77-85`, `rasterizer/dx11/rasterizer_dx11_texture_conversion.cpp:397`. The shaders flip `reflect_dir.y` before sampling `[hlsl]`.

#### E.2.2 Who picks what

| Drawn thing | Map 0 / map 1 | Blend | Evidence |
|---|---|---|---|
| Cluster mesh part | both = `cluster.cubemaps[0].cubemap_bitmap_index` (the **first** entry; `NONE` when the list is empty) | 1.0 | [read A] `render/render_structure.cpp:1050, 1077`, `cubemaps/cubemap_sample.cpp:45-65`; [read M] `sub_1802B6B5C` |
| Water part | same as cluster part | 1.0 | [read A] `render/render_water.cpp:1092-1094` |
| Instanced geometry instance | both = instance `cubemap_0_bitmap_index`, cluster ref `{bsp, 0}`; `cubemap_1` and `cubemap_blend_factor` are not read | 1.0 | [read A] `render_structure.cpp:1236-1243` (not re-read in the current dll) |
| Object | `m_current` / `m_last` of its `c_dynamic_cubemap_sample` | `m_blend_factor` | [read A] `render_methods/render_method_submit.cpp:1415-1433` |

Object rule `[read A] cubemaps/cubemap_sample.cpp:68-203`, `render/render_objects_static_lighting.cpp:287, 1450, 1506, 1524`; `[read M] sub_1802B6BC8`:

1. Search only when `blend_factor >= 1` and only in the cluster containing the object's bounding-sphere centre.
2. Candidate = nearest entry of that cluster's list (squared distance to `cubemap position`).
3. Switch if the object has no current cubemap, or changed cluster, or `d2_new < d2_current * (1 - 0.1)^2`.
4. On switch: `last = current`, `current = candidate`, `blend = 0`; with no previous cubemap `last = current`, `blend = 1`.
5. Each lighting refresh `blend += interpolation_speed * 0.5` (speed = `max(clamp((|v| - 0.15)/(30 - 0.15), 0, 1) / radius * 0.2 * game speed, 0.08)`), else `blend = 1`; clamped to 1.

#### E.2.3 Binding

`render_method_submit_data` stores the pair and the blend in `c_render_method_data` `[read A] render_method_submit.cpp:1364-1390`. The externs `_render_method_extern_texture_dynamic_environment_map_0/1` resolve in `render_method_submit_dynamic_cubemap` `[read A] render_method_submit.cpp:346-385, 547-553`:

- valid index, BSP active, BSP reference has a cubemap bitmap, index < `bitmaps.count` → that bitmap; otherwise the default cube texture;
- sampler: clamp on all axes, trilinear;
- pixel constant `dynamic_environment_blend` = blend (`k_ps_dynamic_environment_blend` = 15 in `[hlsl] hlsl_constant_persist_h`).

#### E.2.4 Shader

`[hlsl] environment_mapping_fx`, selected by the `environment_mapping` category:

| Function | Samples | Result |
|---|---|---|
| `calc_environment_map_none_ps` | nothing | 0 |
| `calc_environment_map_per_pixel_ps` | material `environment_map` | `rgb * a * specular_reflectance * low_frequency_specular_color * env_tint_color` |
| `calc_environment_map_dynamic_ps` | `dynamic_environment_map_0`, `_1` at `lod = max(6*sqrt(max(|ddx r|, |ddy r|)) - 0.6, roughness * env_roughness_scale * 4)` | `(m0.rgb*m0.a*256 * blend + m1.rgb*m1.a*256 * (1 - blend)) * specular_reflectance * env_tint_color * low_frequency_specular_color` |
| `calc_environment_map_from_flat_texture_ps` (+ `_as_cubemap`) | `flat_environment_map` through `flat_envmap_matrix_x/y/z`, `hemisphere_percentage` (fisheye) | `reflection * specular_reflectance * env_tint_color` |
| `calc_environment_map_custom_map_ps` | material `environment_map`, same lod rule, `rgb * a * 256` | MCC addition |

Only `dynamic` uses the level cubemaps. The alpha channel is an intensity multiplier (x256).

---

### E.3 Structure seams

`structure_seams` (`stse`, scenario `structure seams`): `import version`, `errors`, `seams[]` = identifier (16 bytes) + original geometry vertices + final geometry planes / points / triangles / edges `[tag]`, `[read A] structures/structure_seam_definitions.h`. Each sbsp carries the mapping: `seam identifiers[]` (identifier, `edge mapping`, `cluster mapping` = cluster index + centre), `edge to seam edge[]`, per-cluster `seam indices[]` `[tag]` (010_jungle: 13 seams; present in kit tags).

It draws nothing. Consumers `[read A]` (grep of `structure_seams_*` over all Ares `.cpp`): visibility portal traversal (`visibility/visibility_portal_traversal.cpp:300, 808`), collision (`physics/collision_features.cpp:1070`, `physics/collisions.cpp:1019`, `physics/havok_shapes.cpp:1067`), cluster queries (`structures/structures.cpp`), decals crossing a seam (`effects/decals.cpp:1730`), sound, prediction, debug render.

Effect on the picture: when the traversal reaches a cluster, each cluster mapped to it across an active seam receives a copy of the same working portal, so the far BSP's cluster is visible through the same frustum (`structure_seams_connected_cluster_references_get`, `structures/structure_seams.cpp:433`). For a previewer that draws whole BSPs, seams can be ignored; for one that culls by cluster, treat seam-mapped clusters as one.

---

### E.4 Wind

| Item | Rule | Evidence |
|---|---|---|
| Reference | scenario `structure bsps[].wind` → `wind` tag; camera outside every BSP → globals `default wind settings` (`globals\default_wind`) | [read A] `scenario/wind.cpp:42-66`; [tag] |
| Tag | five mapping functions `direction`, `speed`, `bend`, `oscillation`, `frequency`; `gust size`; `gust noise bitmap` | [tag] wind.json; [read A] `scenario/wind_definitions.h:23-41` |
| Caller | `c_structure_renderer::render_decorators` only: `get_wind_definition(camera)`, `update(&g_wind_values)`, `setup_wind_constants` | [read A] `render/render_structure.cpp:695-711` (sole callers by grep) |
| Texture | VS sampler 0 = gust noise bitmap[0], wrap, bilinear; missing → rasterizer_globals `default bitmaps[10]` (`random4_warp`) | [read A] `wind.cpp:68-88` |

Per frame (`s_wind_definition::update`, `[read A] scenario/wind_definitions.cpp:38-73`), `dt` = render game dt, `t` = accumulated wind time in seconds:

```
angle     = direction(t) * pi/180          dir = (sin angle, cos angle)
speed     = speed(t) / 6.818182            x = speed / 200
bend, osc, freq = bend(x), oscillation(x), frequency(x)
scroll   += dir * freq * dt   (kept in [0,1), 20-bit fixed point)
wind_data  = (scroll.x, scroll.y, 1 / gust_size, 0)
wind_data2 = (dir.x * bend, dir.y * bend, osc, t)
```

Shader `[hlsl] wind_fx sample_wind`: `texc = position.xy * wind_data.z + wind_data.xy`; `wind = tex(wind_texture, texc).xy * wind_data2.z + wind_data2.xy`. Registers `[hlsl] wind_registers_h`: `wind_data` c243, `wind_data2` c244 (VS).

Readers: `decorators_hlsl` only (`#include "wind.fx"`; grep for `sample_wind|wind_data|wind_texture` over all 370 kit HLSL extracts hits `decorators_hlsl`, `wind_fx`, `wind_registers_*` and nothing else, so `foliage_fx` does not use it). In the decorator VS the vector is scaled by the instance motion scale, shortens the blade (`height_scale = sqrt(h2 / (h2 + |wind|2))`) and adds a wave with phase `z * wave_flow.w + wind_data2.w * wave_flow.z + dot(instance.xy, wave_flow.xy)` `[hlsl] decorators_hlsl:221-248`.

The sbsp/scenario `weather palette` wind fields are dead: `scenario_get_current_from_weather_palette` returns zero `[read A] wind.cpp:104-112`.

---

### E.5 Weather / level-tied particle systems

Chain `[read A] sky_atm/atmosphere.cpp:1001-1131` (`c_atmosphere_fog_interface::change_pvs`), `effects/effects.cpp:1900-1915`:

| Step | Source |
|---|---|
| scenario `atmospheric` → `sky_atm_parameters` (`skya`), `atmosphere settings[]`, each with `Weather effect` (`effe`) | [tag] sky_atm_parameters.json |
| per cluster: `cluster.atmosphere index` → sbsp `atmosphere palette[].Atmosphere Setting Index` → that setting | [read A] |
| on PVS change, single-screen only: each active cluster's setting with an effect gets one `effect_new_weather` (looping, attached to camera, weather flag) per setting index; `effect_refresh_location` per cluster; settings no longer active are deleted | [read A] |
| the effect's particle systems draw through the normal effect path | [read A] `effects.cpp:1942-1945` |

Kit state `[tag]`: sbsp `atmosphere palette` and cluster `atmosphere index` are empty/-1; the editor data is scenario `atmosphere[]` (name + setting index) and `scenario cluster data[bsp].atmospheric properties[cluster].type`, which the cache build copies into the sbsp `[inferred]`. Weather effects exist in 15 of 44 kit `skya` tags (e.g. 010_jungle setting 0 → `fx\scenery_fx\weather\rain\rain_light\rain_light_no_occlusion`, snowbound → `snow_snowbound`, 050_floodvoi → `falling_ash`); guardian has none. The sbsp `weather palette` / `weather polyhedra` blocks are unused (0 elements in the kit BSPs checked).

`render_weather_occlusion` (last step of the scene, `render_player_view.cpp:1057-1081, 1555`): when atmosphere fog is on and a weather particle system registered a box (`effect_update_weather_occlusion`: half-height `weather_occlusion_max_height`/2 = 10, half-width `max(previous, lod_out_distance * 1.5)`), the structure is rendered depth-only looking straight down from above the camera into the shadow surface, which GPU weather particles sample to die under cover `[read A] render/render_occlusions.cpp:99-128`, `effects/effects.cpp:2910-2929, 2995-3009`, `effects/particle_system.cpp:558-560` (only systems with GPU occlusion register the box), `gpu_particle/particle_block.cpp:807-811`.

---

### E.6 Lens flares and the sun

#### E.6.1 Sources

A flare exists only for the frame in which something re-submits it (`lens_flares_create`, keyed by attachment type/index/subindex in a 256-entry table; entries not pulsed for more than 1 frame are removed) `[read A] render/render_lens_flares.cpp:193-220, 322-376`; `[read M] sub_18029678C`.

| Source | Call | Evidence |
|---|---|---|
| object attachment whose type is a `lens` tag (per marker; scale from the attachment's scale functions; tint from change colour) | `render/render_objects.cpp:1829-1836` | [read A] |
| `light` with a `Lens Flare` reference (scenario-placed or attached) | `objects/lights.cpp:1641-1688` `light_submit_lens_flares` | [read A] |
| effect part | `effects/effects.cpp:5949` | [read A] |

There is no flare source in `sky_atm_parameters` or the scenario. A "sun flare" is a `lens` attachment on the sky scenery: `[tag]` `levels\multi\s3d_powerhouse\sky_settlement\sky_settlement.scenery` `attachments[0]` → `m30_settlement_sun_flare`. Guardian, 010_jungle and riverworld sky scenery reference only their model (sun drawn by the sky mesh). Of 597 kit `light` tags one references a lens flare. Search covered sky/sun-named scenery and lights under `levels` plus all `.light` tags, not every object tag.

#### E.6.2 Frame flow

| Order | Call | What |
|---|---|---|
| after albedo + SSAO + distortion submit | `submit_occlusion_tests(false, true)` → `lens_flares_submit_occlusions(conditional)` | [read A] `render_player_view.cpp:1465, 1740-1768`; [read M] `sub_180285378` call order |
| after transparents and first-person transparents | `render_lens_flares`: `rasterizer_occlusions_retrieve`, then `lens_flares_render` | [read A] `render_player_view.cpp:1529, 540-558` |
| immediately after | `submit_occlusion_tests(true, false)` → `lens_flares_submit_occlusions(occlusion)` | [read A] `render_player_view.cpp:1530` |

Occlusion draw: `_shader_misc_write_depth` (explicit 17), opaque, depth read, a camera-facing world-space quad at the flare (radius divided by `2^occlusion inner radius scale`, pushed `occlusion offset distance` toward the viewer or along marker forward) `[read A] render_lens_flares.cpp:522-615, 955-968`. The current dll scales the quad differently (§8 #6); the flare flag "rotate occlusion testing box with lens flare" rotates it `[read M] sub_180296A74`. `visible = clamp(pixels / expected_pixel_count, 0, 1)`; drawn only if pulsed this frame and `visible > 0.05`; flag "no occlusion test" gives 1 `[read A] render_lens_flares.cpp:269-318`; `[read M] sub_1802965C4`.

#### E.6.3 MCC differs from Ares here — MCC wins

Ares draws only `reflections[0]` with a 48-byte reflection. The current dll and the kit definition use the extended (Reach-style) system:

| Point | Current MCC | Evidence |
|---|---|---|
| Reflection element | 156 bytes; fields `flags`, `bitmap index`, `bitmapOverride`, `rotation offset`, `axis offset`, `offset bounds`, `radius`, `brightness`, curves `radius` / `scale X` / `scale Y` / `brightness`, `color`, `modulation factor`, `tint power` | [tag] lens_flare.json; stride 156 [read M] `sub_180296A74` |
| Loop | render pass draws **every** reflection; occlusion pass draws one quad | [read M] `sub_180296A74` |
| Opacity feedback | with `f` = the flare's falloff function: flag "no reflection opacity feedback" set → each reflection uses `f(query result)`; clear → `opacity_i = f(f(opacity_(i-1)))`, starting from the query result | [read M] |
| Bitmap | `bitmapOverride` if set, else the flare `bitmap` | [read M] |
| Flags used in the draw | radius scaled by occlusion (0x4), lock to flare X/Y (0x10/0x20), mirror across flare (0x80: second draw with a bool constant set), flip U/V (0x200/0x400), use legacy H3 flares (0x1000); flare flag "don't render while zoomed" (0x100) | [read M] |
| `expected_pixel_count` | per user (4 slots at flare +48) | [read M] `sub_18029678C`, `sub_1802965C4` |
| Flare record | 92 bytes (Ares: 68) | [read M] |

Shader `[hlsl] lens_flare_hlsl` (explicit shader 46 `_shader_lens_flare_render`, vertex type screen; additive, no cull, depth off, 4-vertex fan `(-1,-1) (-1,1) (1,1) (1,-1)`):

- VS: `p = rotate(IN.position.xy * flare_scale.xy, center_rotation.z) * flare_scale.zw`; `p = p.x * transformed_axes.xy + p.y * transformed_axes.zw`; centre = `center_rotation.xy`, clamped to `[offset_min, offset_max]` distance from `origin_and_offset_bounds.xy` when either bound > 0.
- PS: `c = tex(source, uv)`; `n = legacy_h3_flares ? pow(c, power) * c : pow(c.gggg, power)`; `out = (n * modulation_factor.x + c * tint_color) * tint_color.a * ILLUM_EXPOSURE * ps_postprocess_scale.r * modulation_factor.z`.

| Constant | DX9 register | MCC id [read M] | Value |
|---|---|---|---|
| `center_rotation` (VS) | c240 | 3473408 | centre x, y (NDC), rotation |
| `flare_scale` (VS) | c241 | 3473409 | two scale pairs from the billboard projection (applied before and after the rotation); how radius and the X/Y scale curves are split between them was not reduced |
| `origin_and_offset_bounds` (VS) | c242 | 3473410 | flare centre x, y, `offset bounds` min, max |
| `transformed_axes` (VS) | c243 | 3473411 | constant vector |
| `modulation_factor` (PS) | c50 | set in the draw helper | `1 - modulation factor`, `tint power` (<= 1e-4 → 4), brightness, - |
| `tint_color` (PS) | c51 | 3538945 | reflection colour x flare tint x animations |
| `legacy_h3_flares` (PS) | c52 | 3538946 | `(reflection.flags >> 12) & 1` |

Brightness and placement inputs that are the same in Ares `[read A] render_lens_flares.cpp:687-927`: far and near distance fades, falloff/cutoff angle against the flare forward, time and age brightness/colour/rotation animations, corona rotation function, `radius = marker_scale * lerp(radius bounds, scale)`, `brightness = clamp(lerp(brightness bounds, scale)) * corona brightness`, projected centre and axes from the view-projection with the bitmap aspect.

---

### E.7 Lists (no deep dive)

| Thing | Scenario / sbsp data | Tag groups | Where consumed |
|---|---|---|---|
| Scenario-placed lights | scenario `light volumes[]` (140 bytes: object datum + device datum + light datum: type, flags, lightmap type, target point, width, height scale, field of view, falloff, cutoff) and `light volumes palette[]`; code names `scenario->lights`. Guardian 0 / 0; 010_jungle 0 placements, 1 palette entry. | `ligh` | map load: `lights_place` → `scenario_light_place` (`objects/lights.cpp:702-712`). Frame: `c_lights_view::build_simple_light_draw_list` (`render_player_view.cpp:1433`), simple lights to shader constants in `render_static_lighting` (1153) and to the decorator VS in `render_albedo` (1267); `m_lights_view.render` (1485) after `render_lightmap_shadows` (1480); flares via `light_submit_lens_flares`. [read A] |
| Lightmapper lights | `scenario_structure_lighting_info` (`stli`, per BSP reference): `generic light definitions`, `generic light instances`, `regions`, `material info` (guardian 46 / 55 / 0 / 94) | `stli` | no runtime reader: the only hit for `structure_lighting_info` in Ares is the reference field (`scenario/scenario_definitions.h:358`). [read A] grep; [tag] |
| Light volumes | none in the scenario; they come from effects and object attachments (scenario `effect scenery[]` + palette place `efsc` objects that own effects) | `ltvl`, `effe`, `efsc` | `effects_render` → `c_light_volume_system::submit_all` (`effects/effects.cpp:1943`) from `c_player_view::render_effects` (opaque pass at `render_player_view.cpp:1156`, transparent pass at 748 in `render_transparents`). [read A] |
| Cinematic lighting | scenario `cinematic lighting palette[]` (name, `cinematic_lighting_tag`) | `nclt` | script `cinematic_light_object` (`cutscene/cinematic_lighting.cpp:466`); objects flagged for cinematic lighting get `s_cinematic_sh_lighting_interface::apply_cinematic_lighting` (`render/render_objects_static_lighting.cpp:868-871`). Objects only. [read A] |
| structure_design | scenario `structure bsps[].structure design` | `sddt` (soft ceilings, water groups/instances, mopp) | soft ceilings and water physics only (`scenario/scenario_soft_ceilings.cpp`, `physics/water_physics.cpp`); no file under `render/` references it. [read A] grep; [tag] |
| Decorators | editor: scenario `decorators[0]` (`palette`, `sets[]` → `dctr` + `placements[]`). Runtime: sbsp `decorator sets[]`, `decorator instance buffer`, cluster `decorator groups[]` (count, set index, instance buffer index/offset, position bounds, bounding sphere, `model start index`). Kit guardian sbsp has 0 sets / 0 groups, so these are also cache-build output. | `dctr`, `mode` | `c_structure_renderer::render_decorators` (`render/render_structure.cpp:672`), first draw of `render_albedo` (`render_player_view.cpp:1277`): per visible cluster, per block, distance/visibility cull, explicit decorator shader (`decorators_hlsl` family), instanced triangle strips, stencil mode decorators, wind + sun constants. [read A] |

---

### E.8 Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | Cache-build derivations: (a) scenario decal → sbsp cluster bucket; (b) scenario cubemap → cluster list, its **order** (structure uses entry 0), and instance `cubemap 0 bitmap index`; (c) scenario cluster atmosphere → sbsp; (d) decorator runtime blocks. | Game side read: stubs/empty in Ares and both binaries. The H3 tool is not among the open databases. Kit tags confirm the outputs are absent (all 14 BSPs of two levels). Needs `tool.exe` or a comparison against built `.map` data. (a) and (c) do not affect the picture; (b) does. |
| 2 | `decal_system` postprocess: exact mapping to `runtime pass` / flags / `specular_multiplier` / `bitmap aspect`, and the defaults for `distance fade range` 0..0 (378 of 966 tags) and `lifespan`/`decay` 0..0. As read, 0..0 gives fade 0 (MCC: `fmaxf(x/0, 0)`), so the built tags cannot hold 0..0. | No postprocess function exists in the xex name list (searched `decal` + `postprocess`/`set_*`); `effects/decal_definitions.cpp` is empty; `x_default_distance_fade_start/end` are declared but never defined in Ares. Until read: treat preplaced fade as 1. |
| 3 | `render_pass` = `transparent` (option 2 in the kit rmdf; the tag enum has two values). | No kit decal uses it (0 of 1021); `decal_fx` tests only `post_lighting`. Engine path not looked for. |
| 4 | Exact D3D state of z-buffer mode `decals` (depth bias?) and stencil mode `decals`. | Only the enum values were read (6, 10); the state tables were not. |
| 5 | MCC `lens_flare_evaluate_parameters` (`sub_180297CE8`, 2337 bytes): curve inputs, `axis offset`, "proximity to center", world-space reflections. | Identified by call shape, not decompiled. The Ares version covers only the legacy fields. |
| 6 | MCC `expected_pixel_count` formula (viewport, `tan(0.3796)/tan(fov/2)` ratio, 600-pixel ramp, "use simple occlusion box test"). | Seen in `sub_180296A74`, not reduced to a rule. |
| 7 | Instanced-geometry cubemap path in the current dll. | Read in Ares only. |
| 8 | Cubemap bitmap `mipmap count` values (128 → 2, 64 → 1, 32 → 0, 16 → 4) and whether the dynamic lod expects a full chain. | Tag values only. |
| 9 | In `sub_1801C1004` runtime decals are skipped when `byte_1846BB3AC` is set; the flip-U/V flare vertices are built once in a static initialiser. | Seen, not traced. |

---

## 10. Multiple BSPs

| Fact | Evidence |
|---|---|
| A **zone set** names the active BSPs as a bit mask: `zone sets[i].bsp zone flags` (Ares `s_scenario_zone_set::bsp_zone_flags`, with `zone_set_pvs_index`, `required/forbidden designer zone flags`, `cinematic zone flags`, `hint previous zone set`, `audibility index`) | `[read]` Ares `scenario/scenario_definitions.h:657`; `scenario_zone_set_bsp_active_mask_get`, `scenario/scenario_zone_sets.cpp:39` |
| Up to 16 BSPs per scenario are considered (`for i < 16` in MCC) | `[read]` MCC `0x18027EE04` |
| Every active BSP is loaded and drawable at once; the renderer keeps `lightmap_bsp_data[bsp]` and `render_geometry[bsp]` for each active bit and recomputes them on a zone-set switch (`initialize_for_new_structure_bsp(mask)`) | `[read]` Ares `render/render_structure.cpp:239–318` |
| What is drawn is decided by cluster visibility from the camera's cluster, across BSPs; records carry the BSP index, and nothing in the draw functions is BSP-specific except the lookups by `bsp index` (materials, geometry, lightmap, cubemaps) | `[read]` §2.2–2.4 |
| Lightmap availability is per BSP: one BSP can draw lightmapped while another draws with default lighting in the same frame; transparents call `setup_default_lighting` once if **any** active BSP lacks a lightmap | `[read]` Ares `render/render_structure.cpp:288–311`, `render/render_transparents.cpp:712` |
| Sky and atmosphere are per cluster and looked up through the zone set (`cluster_attached_sky_indices`, `cluster_visible_sky_indices` are stored per zone-set PVS per BSP) | `[read]` Ares `scenario/scenario_definitions.cpp:58–82` |
| Sky objects are kept across zone-set switches unless `g_skies_delete_on_zone_set_switch_enable` | `[read]` Ares `objects/object_placement.cpp:396,1625` |
| Instances are reached only through cluster meshes of their own BSP (`instance buckets`); nothing is drawn "between" BSPs. Connectivity across BSP boundaries is the structure seams' job (§9) | `[read]` Ares `visibility/visibility_collection_structure.cpp:161–176` |
| Scenario BSP reference per-BSP fields that affect drawing: `default sky`, `default instance fade start/end pixels`, `cubemap bitmap group`, `wind`, `structure lighting info`, `structure design` | `[read]` Ares `scenario/scenario_definitions.h:354`; `[tag]` Appendix A |

For a previewer `[inferred]`: draw the union of the BSPs of one zone set (default: the first zone set, or all BSPs
when the scenario has none); per BSP choose lightmap set 0/1/none by §2.1.

---

## 11. What loose tags lack

Everything below is read by the game from fields that are empty, zero or placeholder in the loose kit tags, so a
previewer working from loose tags has to rebuild it. "Tool" = MCC `tool.exe` (`~/Halo/halo3_mcc/tool.exe.i64`;
functions named in the database this round). Tag evidence is in Appendix A.9 unless another part is named.

| # | The game reads | Loose-tag state `[tag]` | Where the data really is / how to rebuild it | Rule read where |
|---|---|---|---|---|
| 1 | Vertex and index buffers (`api resource`, `vertex buffer indices[8]`, `index buffer index`) of sbsp, Lbsp and render models | resource null; indices 0 / −1 | `per mesh temporary[m]/raw vertices` (float position, texcoord, normal, binormal, tangent, lightmap texcoord, …) and `raw indices` (16-bit triangle lists). Cache formats (§2.5) are the build's packing | `[tag]` A.5.6 |
| 2 | Lightmap UV streams | sbsp UVs all (0, 0) | Lbsp `imported geometry` raw vertices (clusters) and `per_instance_lightmap_texcoords[]` (instances); draw the Lbsp geometry copy | §2.1, §3.3, §3.9 |
| 3 | Per-vertex lightprobe vertex buffers | index 0 everywhere, no buffer | Lbsp `bsp per-vertex data[]/lightprobe data[]` (half floats) | §3.4, §3.9 |
| 4 | The per-vertex lightmap set (`per-vertex lightmap BSPs`) | references dangle (no `*_per_vertex_all` tag in the kit) | nothing to rebuild: only the per-pixel set exists | §2.1, A.2 |
| 5 | sbsp `atmosphere palette`, cluster `atmosphere index` | palette empty; index −1 in all 2,320 kit clusters | scenario `scenario cluster data[bsp]/atmospheric properties[cluster]/type` → scenario `atmosphere[type]/Atmosphere Setting Index` → `skya` setting; NONE → setting 0 | engine side `[read]` D.1.3/D.2.1; the copy itself `[inferred]` (bake not read) |
| 6 | sbsp `camera fx palette`, cluster `camera fx index` | palette empty; index constant 0 | scenario `camera fx palette` + `scenario cluster data[bsp]/camera fx properties[cluster]/type` | engine side `[read]` C.2.1; copy `[inferred]` |
| 7 | `skya` `beta_m`, `beta_p`, `beta_m_theta_prefix`, `beta_p_theta_prefix` | zero in all 158 kit settings | compute with D.3.1 after applying the tool's defaults and clamps (D editor's notes 2–3): e.g. missing/zero `Max Fog Thickness` → 65535, height scales ≥ 0.01, `Sun Phase Function` ≤ 0.95 | `[read]` tool `0x140A86270`, `0x140A864D0`, `0x140AE6BD0`; Ares `sky_atm/atmosphere.cpp:889` |
| 8 | `cfxs` compiled values | loose tags hold authoring values in 4 older layouts | apply the tool postprocess: `auto-exposure screen brightness` → log2 (after max 1e-5), delay ≥ 1/tick rate, and the fixed fills for structs a tag does not carry (colours (1, 1, 1); self-illum preferred 0; **self-illum scale 0.3**; SSAO 1 / 0.75 / 0.5; all flagged `use default \| fixed`) | `[read]` tool `0x140C711E0` (C editor's note 1) |
| 9 | Cluster cubemap lists (`clusters[]/cluster cubemaps`) and the per-BSP cubemap bitmap index | 0 elements in all clusters | **Rule:** walk scenario `cubemaps[]` in order; a cubemap belongs to this BSP if a point query on the sbsp at its position returns an index (as read: the result indexes a block of 1-byte elements at sbsp + 52 whose value is the cluster index; "BSP leaf" and "leaf → cluster map" are `[inferred]` names for the two); the *n*-th cubemap that belongs gets `cubemap bitmap index` = *n* (image *n* of the BSP's `…_cubemaps` bitmap) and is appended to its cluster's list (max 32 per cluster, extras dropped with a warning). Afterwards every cluster whose list is still empty gets one entry: the assigned cubemap nearest (squared distance) to the centre of the cluster's bounds. Structure parts use list entry 0 (E.2.2), i.e. the lowest-numbered scenario cubemap inside the cluster | `[read]` tool `structure_bsp_build_cubemaps_from_scenario` `0x140AB84B0` |
| 10 | Instance `cubemap 0 bitmap index` | 0 on every instance | unknown — writer not found in tool. Until read: `[inferred]` use the cubemap list of the cluster containing the instance's bounding-sphere centre | open (§13) |
| 11 | sbsp `runtime decals`, cluster decal ranges | empty | scenario `decals[]` + `decal palette[]` directly (E.1.1–E.1.2); the cluster bucket only schedules creation | engine `[read]` E.1.2; copy `[inferred]` |
| 12 | `decal_system` runtime fields | `runtime max radius`, per-decal `runtime pass`, flags, `runtime specular_multiplier`, `runtime bitmap aspect` all 0; `distance fade range` 0..0 in 378 of 966 tags | `runtime max radius` = max(`radius.max` × max(aspect, 1)); `distance fade range` (0, 0) → **(10, 15)**, end ≥ start + 0.0001. Per-decal fields: mapping from the render-method options is `[inferred]` (E.1.6) | `[read]` tool `c_decal_system` postprocess `0x140A878A0`; per-decal writer not found |
| 13 | Decorator runtime data (sbsp `decorator sets`, `decorator instance buffer`, cluster `decorator groups`) | all empty | scenario `decorators[0]` (`palette`, `sets[]/placements[]`); the bake is a 6 KB tool function that was identified but not reduced | tool `0x140935DF0` (identified by its "decorators: scenario cannot find decorator set" messages only) |
| 14 | Render-method post-process (templates, blend mode, routing) — hence `get_is_transparent`, sort layer use, entry-point availability | absent (already known to the previewer) | derive from the definition + options as for objects; for structure it decides the transparent flag of §2.2 | `[read]` Ares `render_methods/render_method_definitions.inl:70` |
| 15 | Zone-set PVS (`zone set pvs`: cluster PVS, `cluster_attached_sky_indices`, `cluster_visible_sky_indices`) | **present**, but guardian's is stale (25 clusters vs 26; old checksum) | use the sbsp cluster's `scenario sky index` when the PVS does not match the sbsp | `[tag]` A.1.5; `[inferred]` fallback |
| 16 | Instance `fade pixels start/end`, scenario BSP `default instance fade start/end pixels` | 0 | not a gap: 0 selects the engine globals `instance_default_fade_start_pixels/end` (§2.6; their values were not read) | `[read]` Ares `visibility_collection_structure.cpp:450` |
| 17 | Instance `runtime subcluster render first bitvector index`, `runtime magic render number`, sbsp `sky owner cluster`, cluster `predicted resources`, `pvs bound object …` | 0 / −1 / empty | visibility and streaming helpers; not needed to draw | — |
| 18 | Water vertex buffers (mesh vertex buffer slots 6 and 7) | absent | `per mesh temporary[m]/raw water data` (`raw water indices`, `raw water vertices`) | B.1.1–B.1.2 |
| 19 | Cubemap and lightmap bitmap hardware textures (`hardware textures`, `xenon …`) | empty; cubemap images have `pixels size` 0 | pixel bytes are in `processed pixel data`; compute sizes from width/height/depth/format | `[tag]` A.4, A.8 |

The opposite direction — data the loose tags carry that the game never reads (lightmapper input such as
`scenario_structure_lighting_info`, import info, `per mesh mopp`, editor placements) — is listed in A.9.2.

---

## 12. Shader source map

Kit source = `tags\shaders\<file>_fx.hlsl_include` / `<file>_hlsl.hlsl_include` (373 tags; text in the `include file`
data field). Render-method shaders are generated per template from the definition's categories/options (option
macros select the `calc_*` functions) and compiled once per entry point and vertex type; the entry function names
are `<stem>_vs` / `<stem>_ps` with the stems of §0. The previewer already does this for objects; the world adds
vertex type `world`, the lighting-stream inputs and the entry points marked **bold**.

| Render method (group) | Top-level source | Entry points in the kit `rmdf` `[tag]` | Vertex types `[tag]` | World-specific notes `[read]` HLSL |
|---|---|---|---|---|
| `shader` (`rmsh`) | `shader.fx` → `entry_points.fx` (+ `albedo_pass.fx`, `render_target.fx`, `atmosphere.fx`, `lightmap_sampling.fx`, `spherical_harmonics.fx`, `shadow_generate.fx`, `debug_modes.fx`) | albedo, **static_per_pixel**, static_sh, **static_per_vertex**, dynamic_light, shadow_generate, static_prt_ambient/linear/quadratic, active_camo, vertex color lighting, lightmap_debug_mode, dynamic_light_cinematic | world, rigid, skinned, … | `static_per_pixel_vs(vertex, s_lightmap_per_pixel lightmap)` takes TEXCOORD1; `static_per_vertex_vs` takes TEXCOORD3–7; all lit VS call `compute_scattering(Camera_Position, vertex.position, extinction, inscatter)` |
| `terrain` (`rmtr`) | `terrain.fx`, which is `terrain_new.fx` because `hlsl_constant_mapping.fx:10` defines `_NEW_LIGHTMAP_` | albedo, static_per_pixel, static_per_vertex, static_sh, dynamic_light, lightmap_debug_mode, shadow_generate, dynamic_light_cinematic, static_prt_* | world, rigid, skinned | own entry functions; samples the lightmap with the same `sample_lightprobe_texture`. The `#else` half of `terrain.fx` (18-slice `tex3D`) is dead |
| `foliage` (`rmfl`) | `foliage.fx` | albedo, static_per_pixel, static_sh, static_per_vertex, shadow_generate, static_prt_* | world, rigid, skinned | all static entries go through `static_common_vs`: SH order-3 **per vertex** from `v_lighting_constant_0..9`; `static_per_pixel` is a red warning; no dynamic_light entry |
| `halogram` (`rmhg`) | `halogram.fx` → `entry_points.fx` | albedo, static_per_pixel, static_sh, static_per_vertex, dynamic_light, shadow_generate, static_prt_*, vertex color lighting, dynamic_light_cinematic | world, rigid, skinned | |
| `custom` (`rmcs`) | `custom.fx` → `entry_points.fx` | as halogram | world, rigid, skinned | |
| `water` (`rmw`) | `water.fx` → `water_tessellation.fx`, `water_shading.fx` | water tessellation, static_per_pixel, static_per_vertex, static_sh | water | §8 |
| `decal` (`rmd`) | `decal.fx` | default | world, rigid, skinned, flat world/rigid/skinned | §9 |
| `skin`, `cortana`, `particle`, `beam`, `contrail`, `light_volume` | — | — | — | objects/effects, round 2 |

Explicit (non-render-method) shaders used by world stages are listed in their sections: decorators (§9),
patchy fog and atmosphere (§5), water ripple/interaction (§8), shadow apply, lens flares (§9), and the whole
post chain (§7).

Shared pieces every world entry point needs from the engine:

| Piece | Source | Constant / input |
|---|---|---|
| Output conversion | `render_target.fx` (`convert_to_render_target`, `CONVERT_TO_RENDER_TARGET_FOR_BLEND`), `albedo_pass.fx` (`convert_to_albedo_target`: RT0 = albedo rgb + spec mask a, RT1 = normal × 0.5 + 0.5, a = albedo a) | `g_exposure` (§7) |
| Lightmap | `lightmap_sampling.fx` | samplers 13/14, `p_lightmap_compress_constant_0..2`, `p_lightmap_compress_constant_using_dxt` |
| Atmosphere | `atmosphere.fx` | §5 |
| Object-style SH | `spherical_harmonics.fx` | `p_lighting_constant_0..9` / `v_lighting_constant_0..9`, `k_ps_dominant_light_direction/intensity` |
| Deformers | `deform.fx`, `hlsl_vertex_types.fx` | `Nodes[0]`, position/texcoord compression constants |

---

## 13. Open questions

Main pass (frame order, structure, lightmaps, sky, zone sets):

| # | Question | What was tried |
|---|---|---|
| 1 | **Instance cubemap assignment at cache build** (`cubemap 0 bitmap index`): the cluster-list rule was read (§11 row 9) but the instance writer was not found. | In `tool.exe`: scanned `.text` for functions storing 16-bit values at both +0x70 and +0x72 (14 candidates, none with the 120-byte instance stride); read the caller of the cubemap builder (`0x140938160`), whose other callee is the decorator bake. |
| 2 | **Per-decal runtime fields** (`runtime pass`, flags, `runtime specular_multiplier`, `runtime bitmap aspect`) writer in tool. | Found the `decs` postprocess (`0x140A878A0`), which only reads them; of the functions that reference `'decs'` and store at +0x68/+0x70, `0x140ADE820` and `0x140ADCAC0` would not decompile and `0x140AE2920` is a reader. |
| 3 | **Scenario → sbsp bakes** for atmosphere and camera-fx palettes / cluster indices, and for `runtime decals`. The engine reads the sbsp side; loose tags have only the scenario side; the copy itself was not read (count mismatches such as guardian's 25 cluster-data entries for 26 clusters are unresolved). | Not looked for in tool this round. |
| 4 | **MCC instance-part sort key** (16-bit at record + 12 used by `sub_18027EEF4`): not written in the submit loop that was decompiled. Draw order only. | `c_structure_renderer::submit_visibility` `0x18027EF14` read in full. |
| 5 | **"Prefer per-vertex lightmaps" switch** (`byte_1846BB778` in `halo3.dll`): read by the set-selection function only; no writer found by cross-reference. `tool.exe` documents the script function `render_debug_structure_lightmaps_use_pervertex` as "sets the lightmap preference to per-vertex, ignores per-pixel if available". Moot for the kit (no per-vertex Lbsp tags exist). | xrefs to the byte; the hs function body (`0x1801065F4`) forwards to a generic setter that was not followed. |
| 6 | **Lightmap sampler filter** `_sampler_filter_lightprobe_texture_array` (value 7 in MCC `submit_extern_texture`): the D3D filter it maps to was not read. The bitmaps have no mips. | — |
| 7 | **Sky and the far plane**: no depth, projection or scale special case exists in the sky draw path (§4), so sky models must fit inside the view's far plane; how the camera's `z_far` is chosen (and whether it differs per level) was not read. | `submit_and_render_sky`, `expand_sky_object`, `render_sky.cpp` read in full; `render_camera_build` not read. |
| 8 | **Cluster ↔ sky when the zone-set PVS is stale** (guardian): the engine uses the PVS arrays; the fallback to the sbsp cluster's `scenario sky index` is an inference. | Appendix A.1.5. |
| 9 | **Global default instance fade pixels** (`instance_default_fade_start_pixels/end`): values not read. | — |
| 10 | **Packing of the per-vertex lightprobe buffer** (5 × RGBA8 with a shared exponent) from the half-float `lightprobe data`: decode read (§3.4), encoder in tool not read. | — |
| 11 | **`xbox360 byte order` flag on the lightmap bitmaps** although the BC3 bytes read little-endian. | Appendix A.4.3 (statistics over block endpoints). |
| 12 | **Decorators**: only placed in the frame order (stage 1a) and listed (E.7); `c_structure_renderer::render_decorators` (Ares `render/render_structure.cpp:672–874`; MCC `0x18027F8B4`) was not read, and the runtime blocks it draws from are cache-build output (§11 row 13). | — |
| 13 | **Retail Xbox 360** behaviour was not checked anywhere: the 360 database is the March-2007 debug build, which differs from MCC in frame order (§1.2) and lacks several MCC systems. | — |

Per-part open questions (kept with their evidence in each part); the ones closed after the parts were written are
marked in the parts' editor's notes:

| Part | Open questions | Closed since |
|---|---|---|
| D (§5 atmosphere) | D.9: β numbers are a port, not measured against a built map; scenario → sbsp bake; portal-sphere and portal-distance helpers for the blended path; patchy-fog first frame; `get_sun_parameters` with no BSP | D.9.1 (tool postprocess: defaults, clamps, precompute) |
| C (§7 camera fx) | C.7: lightshafts gate on flag bit 0; `pc` define in the shader build; whether any script enables SSAO; retail 360 formats; new surfaces 4 and 68; screen-effect defaults; HDR display output | C.7.1 (tool `cfxs` postprocess: log2 brightness, fills, self-illum scale 0.3) |
| B (§8 water) | B.7: contents of built vertex buffers 6/7; whether the depth-only pass (entry 10) is live given the kit definition lists entry 5; MCC-only depth clear before water; reversed-Z inferred; `time_warp` function blobs; `water velocity` consumer | Q4, Q5 (scene-LDR extern and `g_accum_LDR_hack`) |
| E (§9 attached visuals) | E.8: decal postprocess mapping; `render_pass = transparent`; decal depth/stencil state; MCC `lens_flare_evaluate_parameters` and expected pixel count; cubemap mip chains | E.8.7 (instance cubemap path in MCC), E.8.1(b) for clusters, part of E.8.2 (fade default 10–15) |
| A (Appendix A, tags) | A.10: `scenario cluster data[]/bsp checksum`; `stli/material info` pairing; `default sky` vs `default sky enabled`; byte-order flag | layer encoding, per-instance UVs, guardian's atmosphere, cubemap → image rule |

---

## Appendix A. What the loose kit tags hold (two shipped levels)

*Part A. Section numbers inside this part are local: a reference such as "section 1.4" or "§1.3" below means A.1.4 / A.1.3.*

**Editor's notes on this part (from the main pass). Items of A.10 "not settled from tags" that the engine reading settles:**

- (1) Lightmap layers and compression vectors: §3.2 — layer pairs (0,1) (2,3) (4,5) (6,7) are SH coefficients 0…3, the two intensity layers are the dominant light colour; scales are `compression vectors[0,2,4,6,8].i`.
- (2) A per-pixel instance samples its `per_instance_lightmap_texcoords` element, not the definition mesh's UVs: §2.3, §3.3.
- (3) Guardian's atmosphere: a cluster index of NONE selects `atmosphere settings[0]` (§5, D.2.1).
- (4) Scenario cubemap → bitmap image and cluster list: `structure_bsp_build_cubemaps_from_scenario`, MCC `tool.exe` `0x140AB84B0`, rule in §11.
- (5) The Lbsp copy of the geometry is what the game draws when the lightmap is valid (§2.1); the differing vertex counts are therefore harmless as long as lighting streams and geometry come from the same copy.


Inspected with `blam-tag-shell -g halo3_mcc` (`inspect [--all] [--full] [--json]`, `get`, `options`, `block … count`, `header`, `find`, `extract-bitmap`, `extract-data`) against `~/Halo/halo3_mcc/tags`. Nothing was written outside the scratch dir.

**Marking.** `[tag]` = read from the tag (path abbreviations below + exact field path). `[def]` = from `definitions/halo3_mcc/<group>.json`. `[Ares name]` = a name only, from Ares. `[inferred]` = my reading of the data, not stated by a tag.

**Path abbreviations.**

| abbr | tag |
|---|---|
| `G.scnr` | `levels\multi\guardian\guardian.scenario` |
| `G.sbsp` / `G.Lbsp` / `G.stli` | `levels\multi\guardian\guardian.scenario_structure_bsp` / `.scenario_lightmap_bsp_data` / `.scenario_structure_lighting_info` |
| `G.sLdT` | `levels\multi\guardian\guardian_faux_lightmap.scenario_lightmap` |
| `G.lp` / `G.int` | `levels\multi\guardian\guardian_lightmap_guardian_16f_lp_array_dxt5.bitmap` / `…_16f_lp_array_intensity_dxt5.bitmap` |
| `J.scnr` | `levels\solo\010_jungle\010_jungle.scenario` |
| `J<b>.sbsp` / `J<b>.Lbsp` / `J<b>.stli` | `levels\solo\010_jungle\010_bsp_<b>.scenario_structure_bsp` etc., `<b>` ∈ 000 010 015 020 025 030 035 040 045 050 060 intro cortana (scenario BSP indices 0…12 in that order) |
| `J.sLdT` | `levels\solo\010_jungle\010_jungle_faux_lightmap.scenario_lightmap` |

Scratch evidence (raw dumps, survey JSON, scripts): `/private/tmp/claude-501/s/040677744439/scratchpad/r1-h3/a/` (`report.txt`, `tables*.md`, `sv/*.json`, `bm/`, `scripts/`).

---

### A.0 Findings that change how a previewer must read these tags

1. **Geometry bytes live in tag blocks, not in a resource.** `render geometry/api resource` is `pageable_resource [null]` in every sbsp/Lbsp/render_model inspected; every mesh has `vertex buffer indices` = `[0,0,0,0,0,0,0,0]` and `index buffer index` = −1. The vertices and indices are in `render geometry/per mesh temporary[m]/raw vertices[]` (96-byte uncompressed float vertices) and `…/raw indices[]` (16-bit words, triangle lists). `[tag]` §5.6.
2. **Lightmap UVs are not in the sbsp.** Every `raw vertices[]/lightmap texcoord` in `G.sbsp` (76,802 vertices) and `J000.sbsp` (45,562) is (0,0). The Lbsp tag carries its own copy of the whole BSP geometry (`imported geometry`, same mesh count, identical `parts`/`subparts`, identical index counts) whose raw vertices do carry `lightmap texcoord` in [0,1). The Lbsp copy's **vertex counts differ** from the sbsp's on up to 39 meshes per BSP (usually more, sometimes fewer), and the per-vertex lighting and per-instance lightmap UV blocks are sized to the **Lbsp** vertex counts. `[tag]` §3.5.
3. **Each BSP has exactly one lightmap atlas "page"**: a `depth 8` DXT5 array bitmap plus a `depth 2` DXT5 array bitmap. `lightprobe texture array index` is 0 or −1 in every Lbsp in the kit (134 tags under `levels`). `[tag]` §4.
4. **Per-cluster atmosphere / camera-fx / weather assignment is in the scenario**, not the sbsp: `scenario/scenario cluster data[bsp]/atmospheric properties[cluster]/type` etc. The sbsp's own cluster fields are constant (`atmosphere index` −1, `camera fx index` 0) and its three palettes are empty. `[tag]` §1.8, §5.1.
5. **Loose tags embed their own (often older) layouts.** Fields in the definitions JSON that are absent from the shipped level tags: `camera_fx_settings` `ssao`, `color grading`, `lightshafts` (and `self_illum_*` in guardian's); `sky_atm_parameters` root `Flags`; sbsp `visible name`, `large structure surfaces`, `cache_file_resources`, `large collision bsp`, `pathfinding data` (raw_items); instance flag options `decal spacing`, `not for render`. Only the 8 MCC-added `levels\multi\s3d_*` sbsps use the newer layout. `[tag]` §5.8, §7.
6. **Guardian's scenario PVS is stale**: `G.scnr zone set pvs[0]` has 25 clusters and checksum 286853139; `G.sbsp` has 26 clusters and `import info checksum` 302781714. Jungle's PVS checksums and cluster counts match its sbsps. `[tag]` §1.5.

---

### A.1 Scenario → world references

#### A.1.1 Counts (root blocks / references) `[tag: G.scnr, J.scnr root]`

| root field | guardian | 010_jungle |
|---|---|---|
| `type` | 1 (multiplayer) | 0 (solo) |
| `structure bsps` | 1 | 13 |
| `structure seams` (ref) | NONE | `…\010_jungle.structure_seams` (`seams` 13) |
| `skies` | 1 | 2 |
| `zone set pvs` | 1 | 23 |
| `zone set audibility` | 0 | 2 |
| `zone sets` | 1 | 25 |
| `lighting zone sets` | 0 | 12 |
| `light volumes` / `light volumes palette` | 0 / 0 | 0 / 1 (`objects\levels\solo\010_jungle\lights\light_dappled_sunlight.light`) |
| `decals` / `decal palette` | 237 / 8 | 490 / 60 |
| `weather palette` | 0 | 0 |
| `atmosphere` | 0 | 6 |
| `camera fx palette` | 0 | 2 |
| `scenario cluster data` | 1 | 13 |
| `camera effects` (ref, `cfxs`) | `levels\multi\guardian\guardian.camera_fx_settings` | `levels\solo\010_jungle\sky\jungle_fx.camera_fx_settings` |
| `global screen effect` (ref, `sefc`) | NONE | `levels\solo\010_jungle\sky\jungle.area_screen_effect` |
| `atmospheric` (ref, `skya`) | `levels\multi\guardian\sky\guardian.sky_atm_parameters` | `levels\solo\010_jungle\sky\jungle_atmosphere.sky_atm_parameters` |
| `chocalate mountain` (ref, `chmt`) | `…\guardian.chocolate_mountain_new` | `…\jungle.chocolate_mountain_new` |
| `new lightmaps` (ref, `sLdT`) | `…\guardian_faux_lightmap.scenario_lightmap` | `…\010_jungle_faux_lightmap.scenario_lightmap` |
| `performance throttles` (ref) | `…\guardian.performance_throttles` | NONE |
| `decorators` | 1 (4 sets, `decorator count` 6548) | 1 (34 sets, `decorator count` 89562) |
| `cinematics` / `cinematic lighting palette` | 0 / 0 | 4 / 0 |
| `cubemaps` | 26 | 144 |
| `airprobes` | 0 | 56 |
| `cortana effects` | 0 | 2 |
| `scenario resources` | 1 | 1 |

"Scenario lights" in H3 are the `light volumes` block (struct `scenario_light_block`: `type`, `name`, `object data`, `device data`, `light data`) and its palette (`name` → `.light`) `[def: scenario.json]`. Both levels have 0 placements `[tag]`.

#### A.1.2 `structure bsps[]` element (108 bytes `[def]`), every field `[tag: G.scnr structure bsps[0]; J.scnr structure bsps[0..12]]`

| field | type | guardian [0] | jungle |
|---|---|---|---|
| `structure bsp` | tag ref (`sbsp`) | `…\guardian.scenario_structure_bsp` | `…\010_bsp_<b>.scenario_structure_bsp` |
| `structure design` | tag ref (`sddt`) | `…\guardian_design.structure_design` | `…\010_design_<b>.structure_design` for [0..9]; NONE for [10],[11],[12] |
| `structure lighting_info` | tag ref (`stli`) | `…\guardian.scenario_structure_lighting_info` | `…\010_bsp_<b>.scenario_structure_lighting_info` (all 13) |
| `size class` | long enum | 0 (`1024x1024`) | 0 (`1024x1024`) on all 13 |
| `hacky ambient min luminance` | real | 0 | 0 |
| `direct/draft ambient min luminance` | real | 0 | 0 |
| `structure vertex sink` | real | 0 | 0 |
| `flags` | word flags | 0 | 0x0008 `ray trace adjacent bsps on sky hits` on [5],[10]; else 0 |
| `default sky` | short block index → `skies` | NONE | 0 on [0],[1],[3],[5],[7],[9],[10]; NONE on [2],[4],[6],[8],[11],[12] |
| `default instance fade start pixels` | short | 0 | 0 |
| `default instance fade end pixels` | short | 0 | 0 |
| `cubemap bitmap group reference` | tag ref (`bitm`) | `…\guardian_guardian_cubemaps.bitmap` | `…\010_jungle_010_bsp_<b>_cubemaps.bitmap` for [0..9]; NONE for [10],[11],[12] |
| `wind` | tag ref (`wind`) | `…\wind_guardian.wind` | `…\jungle.wind` for [0..10]; NONE for [11],[12] |
| `cloned bsp flags` | long block flags | 0 | 0 |

`flags` options (`options G.scnr "structure bsps[0]/flags"`): 0 `default sky enabled`, 1 `do not compress lightmaps`, 2 `generate fake small lightmaps`, 3 `ray trace adjacent bsps on sky hits`, 4 `lightmaps use conservative subcharts`, 5 `lightmaps reduce stretch hack`, 6 `lightmaps use extended gathering (very slow)`, 7 `lightmaps final gather ignores backfacing hits`, 8 `lightmaps use more samples for large sky lights`, 9 `lightmaps use more precise extended gathering (incredibly slow)`, 10 `no AI attachment`, 11 `not a normally playable space in an MP map (check this on shared BSPs)`, 12 `lightmaps enable importance scaling`.
`size class` options: `1024x1024`, `768x768`, `512x512`, `1536x1536`, `256x256`, `384x384`, `2048x2048`, `3072x3072`, `4096x4096`. `size class` does **not** equal the shipped atlas size: jungle [2],[8],[10],[12] all say `1024x1024` but their lightmap bitmaps are 256², 512², 256², 4² (§4). `[tag]`

Note: `default sky` is set while the `default sky enabled` flag bit is clear on every element `[tag]`; whether the index is used is unclear from tags.

#### A.1.3 `skies[]` (20 bytes `[def]`) `[tag]`

| field | guardian [0] | jungle [0] | jungle [1] |
|---|---|---|---|
| `sky` (ref, allowed group `scen` `[def]`) | `levels\multi\guardian\sky\sky.scenery` | `levels\solo\010_jungle\sky\010_jungle_sky.scenery` | `levels\solo\010_jungle\sky\sky_night\010_jungle_sky_night.scenery` |
| `name` (short block index → `object names`) | NONE | 52 (`object names[52]/name` = "default_sky") | NONE |
| `active on bsps` (word block flags → `structure bsps`) | 0x0001 | 0x07FF (BSPs 0–10) | 0x0800 (BSP 11, intro) |

Sky object chain `[tag: deps of each tag]`: `.scenery` → `object/model` `.model` → `render model` `.render_model`.

| sky render model | `regions` | `render geometry/meshes` | `per mesh temporary` | `materials` (all groups) | `sky lights` | `api resource` |
|---|---|---|---|---|---|---|
| `levels\multi\guardian\sky\sky.render_model` | 12 | 12 | 12 | 6 × `shader` | 200 | null |
| `levels\solo\010_jungle\sky\sky.render_model` | 15 | 15 | 15 | 10 × `shader` | 200 | null |
| `levels\solo\010_jungle\sky\sky_night\sky_night.render_model` | 10 | 10 | 10 | 6 × `shader` | 200 | null |

Every sky material's `render method` is a `.shader` tag (e.g. guardian: `skydome_dark`, `guardian_sky_tree_branches`, `sky_guardian_treebark_a`, `guardian_sky_tree_strip`, `guardian_canopy`, `fog_plane`; jungle: `clouds_wispy`, `sundisk`, `skydome`, `terrain_africa`, `kilimanjaro`, `clouds_puffy`, `treeline`, `smoke_a`, `detail_objects`, `lightning`) `[tag: materials[i]/render method]`. Other render_model fields present: `sky lights[]` (`direction`, `intensity` (real vector 3d), `solid angle`), `default lightprobe r/g/b` (16 reals each; indices 9–15 are 0 in all three), `volume samples` (0) `[tag]`. Sky `.scenery` `object/bounding radius` = 10000 (guardian), 2400 (both jungle skies) `[tag]`.

#### A.1.4 `zone sets[]` `[tag]`

Fields: `name` (string id), `pvs index` (long block index → `zone set pvs`), `flags` (long flags; option seen: `debug purposes only`), `bsp zone flags` (long block flags → `structure bsps`), `required designer zones`, `forbidden designer zones`, `cinematic zones` (long block flags), `hint previous zone set` (long block index), `audibility index` (long block index).

Guardian: 1 set, `name` "levels\multi\guardian\guardian", `pvs index` 0, `bsp zone flags` 0x1, all else 0/NONE.

Jungle (25):

| i | name | pvs index | flags | bsp zone flags | audibility index |
|---|---|---|---|---|---|
| 0 | set_null | 0 | – | 0x1 | NONE |
| 1 | set_chief_crater | 1 | – | 0x3 | NONE |
| 2 | set_jungle_walk | 2 | – | 0x7 | NONE |
| 3 | set_transition_a | 14 | – | 0x100F | NONE |
| 4 | set_grunt_camp | 6 | – | 0x1C | NONE |
| 5 | set_path_a | 11 | – | 0x1038 | NONE |
| 6 | set_substation | 15 | – | 0x1470 | NONE |
| 7 | set_path_b | 8 | – | 0x5E0 | NONE |
| 8 | set_brute_ambush | 4 | – | 0x5C0 | NONE |
| 9 | set_path_c | 3 | – | 0x7C0 | NONE |
| 10 | set_dam | 5 | – | 0x700 | 1 |
| 11 | set_cin_outro_01 | 12 | – | 0x7A0 | NONE |
| 12 | set_cin_outro_02 | 10 | – | 0x400 | NONE |
| 13–23 | set_000 … set_060 | 0,7,13,9,18,17,19,20,21,22,10 | debug purposes only | one bit each, 0x1 … 0x400 | NONE |
| 24 | all | 16 | debug purposes only | 0x17FF | NONE |

No zone set includes BSP 11 (intro) `[tag: no bsp zone flags value has bit 11]`.

`lighting zone sets[]` (jungle 12; fields `name`, `rendered bsp flags`, `extra bsp flags`): bsp_000 0x1/0x2, bsp_010 0x2/0x5, bsp_015 0x4/0xA, bsp_020 0x8/0x14, bsp_025 0x10/0x28, bsp_030 0x20/0x450, bsp_035 0x40/0x4A0, bsp_040 0x80/0x540, bsp_045 0x100/0x280, bsp_050 0x200/0x700, bsp_060 0x400/0x2E0, bsp_intro 0x800/0x0 `[tag]`.

#### A.1.5 `zone set pvs[]` — present and populated in loose tags `[tag]`

Field tree (44-byte element `[def]`):

```
zone set pvs[]
  structure bsp mask : long integer          (bit per scenario BSP)
  version            : short integer         (= 8 in every element, both levels)
  flags              : word flags            (= 0)
  bsp checksums[]            { bsp checksum : long integer }           one per set bit in the mask
  structure bsp pvs[]                                                  one per set bit in the mask
    cluster pvs[]                      one per cluster of that BSP
      cluster pvs bit vectors[]        one per BSP in the mask
        bits[] { dword : long integer }
    cluster pvs doors closed[]         same shape, same count as cluster pvs
    attached sky indices[] { sky index : char block index }   per cluster
    visible sky indices[]  { sky index : char block index }   per cluster
    mutiple skies visible bitvector[]
    cluster audio bitvector[]
    cluster audio cluster neighbors[]
  portal=>device mapping[]
    device portal associations[]
    game portal to portal map[]
```

| | guardian | jungle |
|---|---|---|
| elements | 1 | 23 |
| `structure bsp mask` | 0x1 | 23 distinct masks, e.g. [0] 0x1, [1] 0x3, [2] 0x7, [14] 0x100F, [16] 0x17FF |
| `structure bsp pvs` count | 1 | = popcount(mask) in every element (1,2,3,5,4,3,3,1,5,1,1,4,5,1,5,5,12,1,1,1,1,1,1) |
| `cluster pvs` count | 25 | per BSP: 11,17,9,10,14,20,10,6,7,18,5,(none for intro),1 |
| `cluster pvs bit vectors` per cluster | 1 | = popcount(mask) (checked on [0],[1],[2],[16]) |
| `attached sky indices` values | −1 ×24, 0 ×1 | e.g. BSP 000: −1 ×9, 0 ×2 |
| `visible sky indices` values | 0 ×25 | 0 for every cluster of BSPs 0–10; −1 for the cortana BSP's one cluster (read in elements [0],[1],[2],[16]) |
| `mutiple skies visible bitvector` | 0 | 0 |
| `cluster audio bitvector` / `…neighbors` | 0 / 0 | 1 / = cluster count |
| `portal=>device mapping` | 1 (both sub-blocks 0) | 13 per element (both sub-blocks 0) |

Checksum cross-check `[tag]`:

| BSP | sbsp `import info checksum` | Lbsp `structure BSP import checksum` | pvs `bsp checksum` (clusters) | sbsp `clusters` |
|---|---|---|---|---|
| guardian | 302781714 | 302781714 | **286853139 (25)** | **26** |
| jungle 000 | 303431961 | 303431961 | 303431961 (11) | 11 |
| jungle 010 | 269615641 | 269615641 | 269615641 (17) | 17 |
| jungle 015…060, cortana | equal in all three (see `tables2.md`) | | | equal |
| jungle intro | 286982168 | 286982168 | — (in no pvs) | 17 |

So in jungle the pvs `bsp checksum` equals the sbsp `import info checksum`; guardian's does not, and its cluster count is one short. `[tag]`. `scenario cluster data[]/bsp checksum` matches none of them in either level (guardian 269486594; jungle 320740373, 487988245, …); what that checksum is computed over is unclear.

#### A.1.6 `cubemaps[]`, `airprobes[]` `[tag]`

`cubemaps[]` (16 bytes): `cubemap position` (real point 3d), `cubemap resolution` (short enum: 0 `16`, 1 `32`, 2 `64`, 3 `128`, 4 `256`), pad. Guardian 26 (128 ×1, 32 ×25); jungle 144 (16 ×3, 32 ×42, 64 ×69, 128 ×30). No bitmap index, no BSP index, no cluster list in the element. See §8.

`airprobes[]` (jungle 56; guardian 0): `airprobe position` (real point 3d), `airprobe name` (string id, e.g. "010_04lake_air"), `manual bsp flags` (word block flags).

#### A.1.7 `decal palette[]`, `decals[]` `[tag]`

`decal palette[]`: `reference` (tag ref). Guardian 8, jungle 60, all `.decal_system` (jungle checked by extension histogram; guardian by listing).
`decals[]` (36 bytes): `decal palette index` (short block index), `editing bound to bsp` (char block index; NONE on all 490 jungle decals), pad, `rotation` (real quaternion), `position` (real point 3d), `scale` (real; jungle: 1 ×470, 0 ×20). Guardian 237, jungle 490.

#### A.1.8 Per-cluster data: `scenario cluster data[]` `[tag]`

One element per structure BSP (guardian 1, jungle 13). Fields: `bsp` (tag ref to the sbsp), `acoustics[]`, `OLD background sounds[]`, `sound environments[]`, `bsp checksum` (long), `cluster centroids[]` (`centroid` real point 3d), `weather properties[]`, `atmospheric properties[]`, `camera fx properties[]`. Each property block has one 4-byte element per cluster: `type` (short block index) + pad. Targets `[def: scenario.json]`: `atmospheric properties/type` → scenario `atmosphere`; `camera fx properties/type` → scenario `camera fx palette`; `weather properties/type` → scenario `weather palette`.

| BSP | elements per block | `atmospheric properties/type` histogram | `camera fx properties/type` | `weather properties/type` |
|---|---|---|---|---|
| guardian | 25 | −1 ×25 | −1 ×25 | −1 ×25 |
| j 000 | 11 | 0 ×7, 1 ×2, 5 ×2 | −1 ×11 | −1 |
| j 010 | 17 | 1 ×14, 5 ×3 | −1 | −1 |
| j 015 | 9 | 1 ×1, 2 ×7, 3 ×1 | −1 | −1 |
| j 020 | 10 | 2 ×2, 3 ×8 | −1 | −1 |
| j 025 | 14 | 2 ×13, 3 ×1 | −1 | −1 |
| j 030 | 20 | 2 ×20 | −1 ×10, 0 ×5, 1 ×5 | −1 |
| j 035 / 040 / 045 / 060 | 10 / 6 / 7 / 5 | 2 (all) | −1 | −1 |
| j 050 | 18 | 2 ×18 | −1 ×16, 0 ×2 | −1 |
| j intro | 17 | 4 ×17 | −1 | −1 |
| j cortana | 0 (all blocks empty, `bsp checksum` 0) | – | – | – |

Guardian's element has 25 entries per block against 26 sbsp clusters (same staleness as §1.5).

Scenario `atmosphere[]` (8 bytes: `name` string id, `Atmosphere Setting Index` short, pad) — jungle: `misty_fog`→0, `light_fog_and_haze`→1, `light_haze`→2, `fog_grunt_camp`→3, `fog_night`→5, `no_fog`→6. The index points into the skya tag's `atmosphere settings[]` (7 elements) `[inferred from the field name and the value range]`. Guardian: 0 elements.

Scenario `camera fx palette[]` (48 bytes) — jungle 2:

| field | [0] | [1] |
|---|---|---|
| `name` | brighter | underwater |
| `cluster camera_fx tag` | `…\sky\jungle_fx.camera_fx_settings` | same |
| `flags` (byte flags: `force exposure`, `force auto-exposure`, `override exposure bounds`, `override inherent bloom`, `override bloom intensity`) | 0x0C override exposure bounds, override inherent bloom | 0x09 force exposure, override inherent bloom |
| `forced exposure` | 0 | −10 |
| `forced auto-exposure screen brightness` | 0 | 0 |
| `exposure min` / `exposure max` | 0.6 / 3.5 | 0 / 0 |
| `inherent bloom` | 0.1 | 1.5 |
| `bloom intensity` | 0 | 0 |

`weather palette`: 0 elements in both scenarios.

#### A.1.9 `decorators[0]` (editor placements) `[tag]`

`brush` (struct, editor state), `decorator count`, `current bsp count`, `global offset/x/y/z`, `palette[]`, `sets[]` { `decorator set` (ref `.decorator_set`), `placements[]` }. Placement fields: `position`, `type index` (char), `motion scale` (char), `ground tint` (char), `flags` (byte), `rotation` (quaternion), `scale`, `tint color`, `original point`, `original normal`, `editor bound to bsp`, `runtime bsp index` (−1), `cluster index` (−1), `cluster decorator set index` (−1), `block x`, `block y`. Guardian 4 sets (2863, 175, 3479, 31 placements); jungle 34 sets (largest 35,647).

#### A.1.10 `scenario resources[0]/new split resources[0]` `[tag]`

References one resource tag per kind; all files exist in `…\resources\`. The world-related ones repeat the scenario blocks with the same counts: `scenario_sky_references_resource` (`skies` 1 / 2), `scenario_cubemap_resource` (`cubemaps` 26 / 144), `scenario_cluster_data_resource` (`cluster data` 1 / 13, `atmosphere palette` 0 / 6, `camera fx palette` 0 / 2, `weather palette` 0 / 0), `scenario_decals_resource` (`palette` 8 / 60, `decals` 237 / 490), `scenario_decorators_resource`, `scenario_lights_resource` (`lights` 0 / 0, `light palette` 0 / 1), `scenario_structure_lighting_resource` (only a pad).

---

### A.2 `scenario_lightmap` (`sLdT`)

Field tree `[tag: G.sLdT, J.sLdT]`:

| field | type | guardian | jungle |
|---|---|---|---|
| `job guid` | long integer | 0 | 0 |
| `per-pxiel lightmap BSPs[]` { `lightmap bsp data reference` (ref `Lbsp`) } | block | 1 → `…\guardian.scenario_lightmap_bsp_data` | 13 → `…\010_bsp_<b>.scenario_lightmap_bsp_data`, in scenario BSP order |
| `per-vertex lightmap BSPs[]` { same } | block | 1 → `…\guardian_per_vertex_all.scenario_lightmap_bsp_data` | 13 → `…\010_bsp_<b>_per_vertex_all.scenario_lightmap_bsp_data` |
| `airprobes[]` (92 bytes) | block | 0 | 56 |
| `scenery probes[]` (80 bytes) | block | 76 | 76 |
| `device machine probes[]` (44 bytes + `probes[]` 84 bytes) | block | 0 | 1 (1 probe) |
| `lightmap BSP's[]` (struct `obsolete_scenario_lightmap_bsp_data` `[def]`) | block | 0 | 0 |

(The field really is spelled `per-pxiel`.)

- **The `*_per_vertex_all` targets do not exist.** `find ~/Halo/halo3_mcc/tags -iname "*per_vertex*"` returns 0 files. Across all 46 `.scenario_lightmap` tags in the kit: 38 have a first per-vertex reference whose file is missing, 5 (`s3d_lockout`, `s3d_powerhouse`, `s3d_sky_bridgenew`, `s3d_turf`, `s3d_waterfall`) have 0 per-vertex elements, 3 use the older layout below.
- **Older layout with inline data**: `levels\test\box\box_faux_lightmap`, `levels\reference\audio\audio_faux_lightmap`, `levels\reference\lighting_reference\lighting_reference_faux_lightmap` have no `per-pxiel lightmap BSPs` field; their `lightmap BSP's[]` holds 1 / 3 / 2 inline elements with the same fields as an Lbsp root (`flags`, `bsp reference index`, …, `imported geometry`), plus root blocks `object pervertex data`, `lightmap objects`. All 43 others have `lightmap BSP's` = 0. `[tag]`
- Probe element fields: `airprobes[]`: `airprobe position`, `airprobe name`, `manual bsp flags` (short), then the common tail. `scenery probes[]`: `object id` { `unique id`, `origin bsp index`, `type` (6 = scenery), `source` (1 = editor) }, then the tail. `device machine probes[]`: `object id`, `x0`,`x1`,`y0`,`y1`,`z0`,`z1` (reals), `probes[]` { `position`, tail }. Common tail: `dominant light direction i/j/k` (3 shorts), pad, `dominant light intensity r/g/b` (3 shorts), pad, `red/green/blue lightprobe terms` (array of 9 `coefficient` shorts each), `pad` short.
- **"faux"**: `scenario_faux_data` (`sFdT`) is a separate group `[def]`. No definition JSON other than its own and `_meta.json` contains the tag code `sFdT` (grep over `definitions/halo3_mcc/*.json`); `find … -name "*.scenario_faux_data"` returns 0 files; all 46 kit files with "faux" in the name (bar one `.creature`) are group `sLdT` (`header` on both level tags: Group `sLdT`, version 1). So in loose tags "faux" is only part of the file name `[tag]`. The sFdT definition's fields (`lightmap groups[]` with `block data[]` { `width`, `height`, `radiance data`, `lightprobe data` }) read as lightmapper intermediate storage `[inferred from names]`.

---

### A.3 `scenario_lightmap_bsp_data` (`Lbsp`)

#### A.3.1 Root field tree `[tag: G.Lbsp; def struct sizes]`

| field | type / element size | guardian | jungle 000 |
|---|---|---|---|
| `flags` | word flags (`compressed`, `xsynced geometry`, `relightmapped`, `generate fake small lightmaps`, `generated from match data`) | 0x0005 compressed, relightmapped | same on all 13 |
| `bsp reference index` | short | 0 | 0 … 12 = scenario BSP index |
| `structure BSP import checksum` | long | 302781714 | 303431961 (= sbsp `import info checksum`, all 14) |
| `compression vectors` | array of 18 × real vector 3d | `i` at [0],[2],[4],[6],[8] = 48.233788, 35.24773, 51.106064, 49.68071, 131.22246; all other components and elements 0 | 4.5229473, 3.3515525, 3.0421727, 2.8337834, 8.850971 at the same slots |
| `lightprobe texture reference` | ref `bitm` | `…_16f_lp_array_dxt5.bitmap` | `…010_bsp_000_16f_lp_array_dxt5.bitmap` |
| `dominant light intensity texture reference` | ref `bitm` | `…_16f_lp_array_intensity_dxt5.bitmap` | `…_intensity_dxt5.bitmap` |
| `bsp per-vertex data[]` | 16 bytes | 426 | 430 |
| `clusters[]` | 4 bytes | 26 | 11 |
| `instances[]` | 8 bytes | 479 | 829 |
| `probes[]` | 72 bytes | 0 | 359 |
| `imported geometry` | struct `global_render_geometry_struct` | 238 meshes | 60 meshes |
| `airprobes[]` | 92 bytes | 0 | 4 |
| `scenery probes[]` | 80 bytes | 76 | 76 |
| `device machine probes[]` | 44 bytes | 0 | 1 |
| `errors[]` | | 0 | 0 |

Five non-zero `compression vectors` values = 4 layer pairs of the lp array + 1 pair of the intensity array `[inferred from the counts only; role not stated by the tag]`.

Per-BSP counts for all 14 BSPs are in the table in §5.9.

#### A.3.2 `clusters[]` and `instances[]` records `[tag]`

```
clusters[]   (4 bytes)   lightprobe texture array index : short
                         pervertex block index          : short
instances[]  (8 bytes)   lightprobe texture array index : short
                         pervertex block index          : short
                         probe block index              : short
                         (pad 2)
```

That is the whole record: there is no lightmap policy, no texcoord scale/offset, and no vertex-buffer index in it (`inspect --all --full G.Lbsp "instances[0]"`). The policy is on the sbsp instance (§5.2).

- `clusters[i]` ↔ `sbsp clusters[i]`; `instances[i]` ↔ `sbsp instanced geometry instances[i]` (equal counts in all 14 BSPs) `[tag counts; pairing inferred, supported by the cross-tab below]`.
- Clusters: `lightprobe texture array index` = 0 and `pervertex block index` = −1 for every cluster, except one cluster each in `J015.Lbsp` and `J020.Lbsp` with array index −1.
- Instances, cross-tabulated against the sbsp instance's `lightmapping policy` (all 14 BSPs, no exception):

| sbsp `lightmapping policy` | Lbsp `lightprobe texture array index` | `pervertex block index` | `probe block index` |
|---|---|---|---|
| `per-vertex` | −1 | set (→ `bsp per-vertex data[]`) | −1 |
| `per-pixel shared` | 0 | −1 | −1 |
| `single-probe` | −1 | −1 | set (→ `probes[]`) |
| (guardian only) 8 instances named `bipedblocker*` / `biped_collision` whose definition mesh has 0 parts | −1 | −1 | −1 |

- `pervertex block index` values are 0,1,2,… in instance order (guardian: exactly `range(426)`).
- **Array index values over the whole kit**: `find <tags>/levels --group Lbsp --field-name "^lightprobe texture array index$" --regex '^[1-9]'` → 0 hits over 134 Lbsp tags (control on guardian: `^0$` → 71 hits = 26 clusters + 45 instances; `^-1$` → 434). So the index is only ever 0 or −1.

#### A.3.3 Per-vertex lighting: `bsp per-vertex data[]` `[tag]`

```
bsp per-vertex data[]  (16 bytes)
  lightprobe data[]    (32 bytes, def: half_rgb_mini_lightprobe_with_dominant_light)
    dominant light intensity r, g, b : short ×3
    (pad 2)
    red lightprobe terms   : array[4] of coefficient : short
    green lightprobe terms : array[4] of coefficient : short
    blue lightprobe terms  : array[4] of coefficient : short
  light probe vertex buffer index : long integer
```

- Bytes are present as ordinary block elements. Guardian: 426 elements, 111,447 `lightprobe data` entries (24 … 3,849 per element). Jungle 000: 430 / 540,320; jungle 010: 484 / 712,414.
- `light probe vertex buffer index` = 0 in every element of every BSP.
- One element per per-vertex instance; its `lightprobe data` count equals the raw vertex count of that instance's definition mesh **in the Lbsp `imported geometry`** (guardian 426/426, J000 430/430, J050 376/376). Against the sbsp's vertex count J000 matches only 428/430.
- The shorts are 16-bit half floats `[inferred: the def's struct name is `half_rgb_…`; e.g. 11820 = 0x2E2C ≈ 0.096, −22842 = 0xA6C6 ≈ −0.026]`.
- No direction is stored per vertex (only intensity + 4 terms per channel).

#### A.3.4 `probes[]`, `airprobes[]`, `scenery probes[]`, `device machine probes[]` (list only) `[tag]`

`probes[]` (72 bytes, `half_rgb_lightprobe_with_dominant_light`): `dominant light direction i/j/k`, pad, `dominant light intensity r/g/b`, pad, `red/green/blue lightprobe terms` [9] each, `pad`. Count = number of `single-probe` instances that draw (J000 359, J010 206, J050 382; guardian 0). The other three blocks have the same element layouts as in §2. Counts per BSP: §5.9 (airprobes vary 0–12 per BSP; scenery probes 76 in every Lbsp of both levels; machine probes 0 guardian / 1 in every jungle Lbsp).

#### A.3.5 `imported geometry` (embedded render geometry) `[tag]`

Same struct as the sbsp's `render geometry` (§5.5–5.6). For all 14 BSPs: same `meshes` count as the sbsp; `parts`, `subparts`, `vertex type`, `PRT vertex type`, `mesh flags`, `index buffer type`, `instance buckets`, `water indices start`, raw index counts are identical mesh-for-mesh (compared field by field from `sv/*.json`). The differences are only:

| | sbsp `render geometry` | Lbsp `imported geometry` |
|---|---|---|
| `per mesh temporary[m]/raw vertices[]/lightmap texcoord` | (0,0) on every vertex (guardian 0 non-zero of 76,802; J000 0 of 45,562) | non-zero on lightmapped meshes (guardian 29,895 of 77,256; range u 0…0.998967, v 0…0.999003) |
| `per mesh temporary[m]/parameterized texture width` / `height` | 0 / 0 on every mesh | atlas size on lightmapped meshes (all cluster meshes + the definition meshes used per-pixel; guardian 26 + 37 at 1024×1024), 0 otherwise |
| raw vertex count | | differs on some meshes: guardian 21 of 238 (20 more, 1 fewer; e.g. mesh 213: 7,794 → 8,072; mesh 235: 1,108 → 1,088); J010 39 of 92; J030 36 of 127 (32 more, 4 fewer) |
| `per_instance_lightmap_texcoords[k]/texture coordinates[]` | 0 elements in every element | populated (guardian 51 elements, 12,176 vertices) |

`per_instance_lightmap_texcoords[]` (16 bytes): `texture coordinates[]` (a `raw_vertex_block`, 96 bytes, in which only `lightmap texcoord` is non-zero — guardian: all 12,176 non-zero, range u 0.0000294…0.998963), `vertex buffer index` (short; 0 everywhere), pad. Indexed by the sbsp instance's `lightmap texcoord block index`; one element per `per-pixel shared` instance (indices are 0,1,2,… in instance order); element vertex count = Lbsp raw vertex count of the instance's definition mesh (guardian 51/51, J000 40/40, J050 75/75). The definition mesh's own Lbsp `lightmap texcoord` values are also non-zero and differ from the per-instance ones (guardian def mesh 1 vertex 0: (0.264, 0.0797); instance 1's block 0 vertex 0: (0.6258, 0.6413)); which the game samples is not stated by the tag.

Other carriers in `imported geometry`: `per mesh mopp[]` (`mopp code` data, e.g. 192 bytes, + `mopp reorder table[]`) present for every mesh; `per_mesh_prt_data[]` and `user data[]` identical in size to the sbsp's (§5.6); `api resource` null.

#### A.3.6 Raw-data carriers: present or not `[tag]`

| carrier | present in loose tag? |
|---|---|
| `imported geometry/per mesh temporary[]/raw vertices[]`, `raw indices[]`, `raw water data[]` | yes — block elements (guardian 77,256 vertices / 197,964 indices) |
| `bsp per-vertex data[]/lightprobe data[]` | yes — block elements |
| `imported geometry/per_instance_lightmap_texcoords[]/texture coordinates[]` | yes — block elements |
| `probes[]`, `airprobes[]`, `scenery probes[]`, `device machine probes[]` | yes |
| `imported geometry/per_mesh_prt_data[]/mesh pca data` | yes where the mesh is `PRT Ambient` (jungle); 0 bytes otherwise |
| `imported geometry/api resource` | **no** — `pageable_resource [null]` |
| `bsp per-vertex data[]/light probe vertex buffer index`, `per_instance_lightmap_texcoords[]/vertex buffer index`, `meshes[]/vertex buffer indices`, `index buffer index` | placeholders: 0 / 0 / all 0 / −1 |

---

### A.4 Lightmap bitmaps

#### A.4.1 Tag fields `[tag: G.lp, G.int; identical field values in the jungle pairs except size]`

| field | `…_lp_array_dxt5` | `…_lp_array_intensity_dxt5` |
|---|---|---|
| header | group `bitm`, group version 7, streams `tag!` only | same |
| `Usage` | 0 (`Diffuse Map`) — not 21 `Lightmap Array` | 0 |
| `Flags` | 0 | 0 |
| `curve mode` | 0 (`choose best`) | 0 |
| `force bitmap format` | 0 (`Use Default (defined by usage)`) | 0 |
| `max mipmap level`, `sprite spacing`, `bump map height`, `fade factor` | 0 | 0 |
| `source data` | 0 bytes | 0 bytes |
| `processed pixel data` | 8,388,608 bytes | 2,097,152 bytes |
| `bitmaps` (image count) | 1 | 1 |
| `bitmaps[0]/width` × `height` | 1024 × 1024 | 1024 × 1024 |
| `bitmaps[0]/depth` | **8** | **2** |
| `bitmaps[0]/type` | 3 (`array`) (options: `2D texture`, `3D texture`, `cube map`, `array`) | 3 (`array`) |
| `bitmaps[0]/format` | 16 (`dxt5`) | 16 (`dxt5`) |
| `bitmaps[0]/flags` | 0x0003 `power of two dimensions`, `compressed` | same |
| `bitmaps[0]/more flags` | 0x04 `xbox360 byte order` | same |
| `bitmaps[0]/mipmap count` | 0 | 0 |
| `bitmaps[0]/curve` | 3 (`linear`) | 3 (`linear`) |
| `bitmaps[0]/pixels offset` / `pixels size` | 0 / 8,388,608 | 0 / 2,097,152 |
| `sequences`, `usage override`, `manual_sequences` | 0 | 0 |
| `xenon processed pixel data`, `xenon bitmaps`, `hardware textures`, `interleaved hardware textures` | 0 bytes / 0 / 0 / 0 | same |
| `bitmaps[0]/hardware format` | −1 | −1 |

Pixel data is present: 8,388,608 = 8 × 1024 × 1024 (DXT5 = 1 byte per pixel), 2,097,152 = 2 × 1024 × 1024.

Jungle sizes `[tag: get on each bitmap]`: lp/int are 1024²×8 / 1024²×2 for BSPs 000, 010, 020, 025, 030, 035, 040, 050, intro; 256² for 015 and 060; 512² for 045; 4² for cortana (128 / 32 bytes). They equal the Lbsp `parameterized texture width/height` of the same BSP, except cortana (Lbsp says 1024, bitmap is 4×4).

#### A.4.2 Whole-kit survey (262 bitmaps = 131 pairs, `find <tags> -name "*_lp_array*dxt5.bitmap"`) `[tag]`

Every pair: 1 image, `type` array, `format` dxt5, `mipmap count` 0, lp `depth` 8, intensity `depth` 2. Sizes: 1024² ×108, 4² ×7, 1536² ×6, 512² ×5, 256² ×4, 64² ×1. Three pairs (`s3d_waterfall`, `s3d_turf`, `s3d_edge`) have `more flags` = none and `pixels size` = 0 while `processed pixel data` still holds the bytes (s3d_waterfall lp: 8,388,608) — so size must be computed from width/height/depth/format, not read from `pixels size`.

#### A.4.3 Byte order `[inferred from the data]`

`more flags` has `xbox360 byte order` set on 128 of 131 pairs, but the bytes read as ordinary little-endian DXT5: sampling blocks of `G.lp`, the mean distance between a block's two 565 endpoints is 3.08 reading the endpoint words little-endian and 46.86 reading them big-endian (the unflagged `s3d_waterfall`: 8.65 vs 48.82). E.g. layer 1's first block has endpoints 0x7C0F / 0x83F0 little-endian = two mid-greys. `extract-bitmap` copies the bytes unchanged (payload identical to `extract-data "processed pixel data"`) and its TIFF decode shows a coherent chart atlas.

#### A.4.4 `extract-bitmap` results (in `…/a/bm/`)

| input | `--format dds` | `--format tif` |
|---|---|---|
| `G.lp` | 1 file, 8,388,756 bytes; `DDS ` + DX10 header: `dxgiFormat` 77 (BC3_UNORM), `resourceDimension` 3 (TEXTURE2D), `arraySize` 8, 1024×1024, mips 1; payload 8,388,608 | 1 file, 33,554,942 bytes, 1024 × 8192 RGBA8 (the 8 layers stacked vertically) |
| `G.int` | 1 file, 2,097,300 bytes; same header with `arraySize` 2 | 1 file, 8,388,918 bytes, 1024 × 2048 RGBA8 |
| jungle 000 lp / int | 8,388,756 / 2,097,300 bytes, same headers | (not run) |

Per-layer statistics of the decoded guardian TIFFs (mean R,G,B,A; 0–255):

| layer | lp array | intensity array |
|---|---|---|
| 0 | 165.1, 182.7, 172.6, 19.6 | 165.4, 182.6, 172.0, 17.3 |
| 1 | 110.8, 111.2, 111.3, 19.6 | 111.1, 111.1, 111.3, 17.3 |
| 2 | 112.9, 107.6, 104.0, 16.3 | |
| 3 | 111.1, 111.1, 110.9, 16.3 | |
| 4 | 139.8, 151.9, 151.6, 17.3 | |
| 5 | 111.2, 111.2, 111.2, 17.3 | |
| 6 | 100.3, 91.3, 91.5, 10.4 | |
| 7 | 111.2, 111.2, 111.3, 10.4 | |

Observed: layers come in (even, odd) pairs with equal alpha means; the even layer of a pair is a coloured chart image, the odd layer is near-uniform grey around 111. What each pair encodes is not stated by any tag field.

#### A.4.5 Layers vs cluster/instance records

The only index into these arrays is `Lbsp clusters[]/lightprobe texture array index` and `Lbsp instances[]/lightprobe texture array index`, and it is 0 or −1 everywhere (§3.2). With one index value and fixed depths 8 and 2, index 0 selects the whole 8-layer / 2-layer set `[inferred]`; position within the atlas comes from per-vertex `lightmap texcoord` (clusters: Lbsp raw vertices; per-pixel instances: `per_instance_lightmap_texcoords`). No field addresses an individual layer.

---

### A.5 `scenario_structure_bsp` (`sbsp`)

Guardian header: group version 5, streams `tag!`, `want`, `info`. `import version` 8 (guardian), 7 (all 13 jungle BSPs) `[tag]`.

#### A.5.1 `clusters[]` (280 bytes `[def]`) `[tag: inspect --all G.sbsp "clusters[1]"]`

| field | type | values seen (guardian 26 clusters; jungle 145 clusters) |
|---|---|---|
| `bounds x`, `bounds y`, `bounds z` | real bounds | populated |
| `scenario sky index` | char integer | guardian −1 ×25, 0 ×1; jungle −1 or 0 on BSPs 0–10 (e.g. 000: −1 ×9, 0 ×2); intro: −1 ×11, **1** ×6; cortana −1 |
| `atmosphere index` | char integer | −1 on all 171 |
| `camera fx index` | char integer | 0 on all 171 |
| `acoustics` | short block index | NONE on all |
| `acoustics sound cluster index` | short | 0 (cluster 1 of guardian) |
| `background sound`, `sound environment`, `weather` | short block index | NONE on all |
| `background sound sound cluster index`, `reverb sound cluster index` | short | −1 |
| `runtime first decal index` | short | −1 on all |
| `runtime decal cound` | short | 0 on all |
| `flags` | word flags | 0 on all. Options: 0 `one way portal`, 1 `door portal`, 2 `postprocessed geometry`, 3 `is the sky`, 4 `decorators are lit` |
| `predicted resources[]` | block | 0 on all |
| `portals[]` { `portal index` short } | block | populated (guardian cluster 1: 21) |
| `collision instanced geometry` | struct (havok shape + `mopp code block[]`) | populated (collision only) |
| `mesh index` | short | contiguous, after the definition meshes: guardian 212…237; J000 49…59; J050 164…181; cortana 0 |
| `seam indices[]` { `seam index` char } | block | guardian 0; jungle 0–4 per cluster |
| `decorator groups[]` | block | 0 on all |
| `pvs bound object identifiers[]`, `pvs bound object references[]` | block | 0 on all |
| `cluster cubemaps[]` | block | 0 on all |

The values of `scenario sky index` agree with the scenario pvs `attached sky indices` histogram (e.g. guardian −1 ×24/0 ×1 in the 25-cluster pvs; J000 −1 ×9/0 ×2), and the intro BSP's value 1 is the sky whose `active on bsps` is that BSP `[tag]`.

`atmosphere index` = −1 and `camera fx index` = 0 are constant even where the scenario's cluster data assigns palette entries (J030: scenario `camera fx properties` −1 ×10, 0 ×5, 1 ×5; sbsp `camera fx index` 0 ×20). So these two sbsp fields are not the loose source of the assignment `[tag]`; whether a build rewrites them is not visible here.

#### A.5.2 `instanced geometry instances[]` (120 bytes `[def]`), every field `[tag: G.sbsp "instanced geometry instances[0]"]`

| field | type | notes / values |
|---|---|---|
| `scale` | real | guardian 0.0228 … 1.971 (83 distinct); jungle up to 16.18 |
| `forward`, `left`, `up` | real vector 3d ×3 | orthonormal basis |
| `position` | real point 3d | |
| `instance definition` | short block index → `instanced geometries definitions` | guardian 212 distinct of 212 |
| `flags` | word flags | options in the shipped tags: 0 `not in lightprobes`, 1 `render only`, 2 `does not block aoe damage`, 3 `collidable` (the s3d sbsps add 4 `decal spacing`; `[def]` also lists 5 `not for render`). Guardian: `collidable` ×454, none ×25. J000: none ×664, `collidable` ×154, `render only` ×11 |
| `lightmap texcoord block index` | short | −1, or index into Lbsp `imported geometry/per_instance_lightmap_texcoords` (set exactly on `per-pixel shared` instances) |
| `runtime subcluster render first bitvector index` | short | 0 on all |
| `runtime magic render number` | short | 0 on all |
| `world bounding sphere center` | real point 3d | populated |
| `world bounding sphere radius` | real | populated (no zero radius in guardian) |
| `checksum` | long | populated |
| `name` | string id | e.g. "?tree04", "!doorbrace1", "bipedblocker" |
| `pathfinding policy` | short enum: 0 `cut-out`, 1 `static`, 2 `none` | guardian `cut-out` ×479; J000 `none` ×606, `cut-out` ×222, `static` ×1 |
| `lightmapping policy` | short enum: 0 `per-pixel seperate`, 1 `per-vertex`, 2 `single-probe`, 3 `per-pixel shared` | see §5.9; `per-pixel seperate` is used by no instance in either level |
| `lightmap resolution scale` | real | 1.0 on all |
| `bsp_physics[]` | block (havok) | 1 on collidable instances, 0 otherwise (guardian 454 / 25) |
| `fade pixels start`, `fade pixels end` | short | 0 on all |
| `cubemap 0 bitmap index`, `cubemap 1 bitmap index` | short | 0 on all |
| `cubemap blend factor` | real | 0 on all |

There is no LOD field, no mesh index and no lightmap transform on the instance `[tag: the list above is the complete element]`. Observed naming correlation: names starting `?` are always `per-vertex`; names starting `!` are always `per-pixel shared` (guardian 426 / 45; holds across jungle; other names take any policy).

#### A.5.3 Instanced geometry definitions `[tag]`

Not at the tag root: `resource interface/raw_resources[0]/raw_items/instanced geometries definitions[]`. `resource interface` = `raw_resources[]` (1 element), `tag_resources` (`pageable_resource [null]`), `use resource items` (0). `raw_items` in the shipped level tags has `collision bsp[]` (1) and `instanced geometries definitions[]` only.

Definition element fields: `checksum`, `bounding sphere center`, `bounding sphere radius`, `collision info` (struct: `bsp3d nodes`, `planes`, `leaves`, `bsp2d references`, `bsp2d nodes`, `surfaces`, `edges`, `vertices`), `render bsp[]` (0 on all), `mopp codes[]`, `breakable surface sets[]`, `surfaces[]`, `surface to triangle mapping[]`, **`mesh index`** (short), **`compression index`** (short), `global lightmap resolution scale` (real; values 0 or 1).

`mesh index` == definition index and `compression index` == definition index for every definition in guardian, J000, J050; `render geometry/compression info` count == definition count (guardian 212). So meshes [0 … D−1] are the definition meshes and [D … D+C−1] the cluster meshes.

#### A.5.4 Palettes, sky ownership, decorators, cubemaps, water — sbsp root `[tag: report.txt root table, all 14 BSPs]`

| root field | guardian | jungle (13 BSPs) |
|---|---|---|
| `weather palette`, `atmosphere palette`, `camera fx palette` | 0, 0, 0 | 0, 0, 0 on all |
| `weather polyhedra`, `detail objects` | 0, 0 | 0, 0 |
| `sky owner cluster[]` { `cluster owner` short } | 32 elements, all −1 | 32, all −1 (checked 000) |
| `cluster portals[]` (`back cluster`, `front cluster`, `plane index`, `centroid`, `bounding radius`, `flags`, `vertices[]`) | 51 | 0 … 48 |
| `decorator sets` | 0 | 0 |
| `decorator instance buffer` (render geometry struct) | all blocks 0, `api resource` null | same |
| `markers`, `marker light palette`, `runtime decals`, `environment objects` | 0 | 0 |
| `transparent planes[]` (`section index`, `part index`, `plane`) | 29 | 030: 272, 050: 5, others 0 |
| `audibility`, `object fake lightprobes`, `widget references` | 0 | 0 |
| `acoustics / ambience / reverb sound clusters`, `acoustics palette`, `background sound palette`, `sound environment palette`, `sound PAS data` | 0 / 0 bytes | 0 |
| `leaf map leaves`, `leaf map connections`, `pathfinding data`, `pathfinding edges`, `debug info` | 0 | 0 |
| `seam identifiers` | 0 | 13 |
| `errors` | 4 | 0 … 4 |
| `flags` (option: `lightmap compressed`) | 0 | 0 |

**Water.** `grep -i water` over the sbsp definition finds only: part flag `is water surface`, `per mesh temporary[]/raw water data[]`, `meshes[]/water indices start[]`, and vertex type option `water`. On jungle (which has water) `[tag]`:

- Water parts are ordinary parts of a cluster mesh (`vertex type` stays `world`), flagged `part flags` = 0x08 `is water surface`, with a `shader_water` material (e.g. J000 mesh 49 part 0 → `levels\solo\010_jungle\shaders\water\water_junglewalk.shader_water`, `index start` 2718, `index count` 102, `part type` 3, `budget vertex count` 31).
- `per mesh temporary[m]/raw water data[]`: one element per mesh that has water: `raw water indices[]` (words) and `raw water vertices[]` (36 bytes: `local info`, `water velocity`, `base texcoord`, each real point 3d). Counts = sum over the mesh's water parts of `index count` and of `budget vertex count` (J000 mesh 49: 102 / 31; J010 mesh 90, two water parts 1545+81 and 319+26: 1626 / 345; index values 0…344).
- `meshes[m]/water indices start[]`: one word per water part = that part's first index in `raw water indices` (J010 mesh 90: 0, 1545).
- Counts per BSP (water parts / `raw water data` elements): 000 3/3, 010 12/11, 020 3/3, 030 10/8, 040 2/2, 050 4/3, 060 3/3, intro 12/11; none in 015, 025, 035, 045, cortana, guardian.
- No "underwater" block exists in the sbsp. Underwater fog is `sky_atm_parameters/underwater settings[]` (§7), whose `Name`s equal `structure_design` `physics/water groups block[]/name` (J `010_design_000`: "waterphysics000_a/b/c"). `structure_design` `physics`: `water mopp code[]`, `water groups block[]`, `water instances block[]` (`group`, `direction`, `angle`, `water planes block[]`, `water debug triangles block[]`). Water groups / instances per jungle design tag: 000 3/3, 010 11/11, 020 1/1, 030 2/2, 040 2/2, 050 2/2, others 0; guardian 0/0.

#### A.5.5 `render geometry` struct, `meshes[]`, `parts[]` `[tag]`

```
render geometry
  runtime flags            : long flags  (= 0x4 `version 2`; options `processed`, `available`, `version 2`)
  meshes[]                 (76 bytes)
  compression info[]       (44 bytes)   one per definition mesh
  part sorting position[]  (48 bytes)   plane, position, radius, node indices[4], node weights[3]
  user data[]              (24 bytes)   header {data type (`PRT Info`), data count, data size} + `user data` data
  per mesh temporary[]     (44 bytes)   one per mesh
  per mesh mopp[]          (32 bytes)   one per mesh
  per mesh node map[]      0
  per mesh subpart visibility[]  0
  per_mesh_prt_data[]      (32 bytes)   one per definition mesh
  per_instance_lightmap_texcoords[]  (16 bytes)
  api resource             : tag_resource  -> pageable_resource [null]
```

`meshes[]`: `parts[]`, `subparts[]` (`index start`, `index count`, `part index`, `budget vertex count`), `vertex buffer indices` (array of 8 shorts), `index buffer index`, `index buffer tessellation`, `mesh flags`, `rigid node index`, `vertex type`, `PRT vertex type`, `index buffer type`, `instance buckets[]`, `water indices start[]`.

- `vertex type` options: 0 `world`, 1 `rigid`, 2 `skinned`, 3 `particle_model`, 4 `flat world`, 5 `flat rigid`, 6 `flat skinned`, 7 `screen`, 8 `debug`, 9 `transparent`, 10 `particle`, 11 `contrail`, 12 `light_volume`, 13 `chud_simple`, 14 `chud_fancy`, 15 `decorator`, 16 `position only`, 17 `patchy_fog`, 18 `water`, 19 `ripple`, 20 `implicit geometry`, 21 `beam` `[def]`.
- `PRT vertex type`: 0 `No PRT`, 1 `PRT Ambient`, 2 `PRT Linear`, 3 `PRT Quadratic`.
- `index buffer type`: 0 `DEFAULT`, 1 `line list`, 2 `line strip`, 3 `triangle list`, 4 `triangle fan`, 5 `triangle strip`, 6 `quad list`.
- `mesh flags`: 0 `mesh has vertex color`, 1 `use region index for sorting`, 2 `use vertex buffers for indices`, 3 `mesh has per-instance lighting (do not modify)`, 4 `mesh is unindexed (do not modify)`.

Histograms (sbsp; the Lbsp copies are identical):

| | cluster meshes | definition meshes |
|---|---|---|
| guardian | 26: `world` ×26; `No PRT`; `mesh flags` 0; `triangle list` | 212: `rigid` ×212; `No PRT` ×212; `mesh flags` 0x08 per-instance lighting ×212; `triangle list` |
| jungle (13 BSPs) | 145: `world` ×145; `No PRT`; flags 0; `triangle list` | 598: `rigid` ×598; `No PRT` ×432, `PRT Ambient` ×166; flags 0x08 ×598; `triangle list` |

No other vertex type occurs (including on meshes with water parts). `vertex buffer indices` = eight zeros and `index buffer index` = −1, `index buffer tessellation` = −1 on every mesh. 8 guardian definition meshes (97, 164, 165, 166, 170, 171, 172, 178) have 0 parts and 0 vertices; they are the definitions of the `bipedblocker*`/`biped_collision` instances.

`parts[]` (16 bytes): `render method index` (short block index → sbsp `materials`), `transparent sorting index` (short block index → `part sorting position`), `index start`, `index count`, `subpart start`, `subpart count`, `part type` (char), `part flags` (byte flags), `budget vertex count`.

- `part flags` options: 0 `dislikes photons`, 1 `ignored by lightmapper`, 2 `has transparent sorting plane`, 3 `is water surface`.
- `part type` values `[tag]` / names `[Ares name: e_geometry_part_type]`: 0 opaque_not_drawn, 1 opaque_shadow_only, 2 opaque_shadow_casting, 3 opaque_non_shadowing, 4 transparent, 5 lightmap_only.

| | parts per mesh (most common) | `part type` (cluster / definition) | `part flags` |
|---|---|---|---|
| guardian | 1 ×108, 2 ×70, 3 ×16, 6 ×11, 0 ×8, max 43 | 2 ×194, 4 ×29, 5 ×2 / 2 ×329, 4 ×2, 5 ×40 | none ×588, `ignored by lightmapper` ×8; `transparent sorting index` set on 31 parts |
| jungle | 1–3 typical; J030 has cluster meshes with 133 and 107 parts | 2 ×457, 3 ×30, 4 ×277 / 2 ×841, 3 ×5, 4 ×47, 5 ×3 | `is water surface` ×49 (cluster), `ignored by lightmapper` ×9 (definition), none otherwise |

`instance buckets[]` (on cluster meshes only; 0 on definition meshes): `mesh index`, `definition index`, `instances[]` { `instance index` }. Guardian: 312 buckets over 26 cluster meshes (1 … 186 per mesh), `mesh index` == `definition index` in all 312, 569 instance references covering all 479 instances (an instance appears in 1 cluster ×413, 2 ×48, 3 ×12, 4 ×6). This is a per-cluster list of the instances in it, grouped by definition, present in the loose tag.

#### A.5.6 Where vertices and indices live `[tag]`

`render geometry/per mesh temporary[m]` (44 bytes): `raw vertices[]`, `raw indices[]`, `raw water data[]`, `parameterized texture width`, `parameterized texture height` (shorts), `flags` (long flags: `indices are triangle strips`, `indices are triangle lists`, `indices are quad lists`; = 0x2 triangle lists on every mesh).

`raw vertices[]` element, 96 bytes: `position` (real point 3d), `texcoord` (real point 2d), `normal`, `binormal`, `tangent` (real point 3d each), `lightmap texcoord` (real point 2d), `node indices` (4 chars), `node weights` (4 reals), `vertex color` (real point 3d).

- Positions are uncompressed floats: world space for cluster meshes (guardian mesh 213 v0 = (12.943315, −9.646079, 20.745993)), definition-local for definition meshes.
- `vertex color` is (0,0,0) on all 76,802 guardian sbsp vertices.
- `raw indices[]`: `word` (16-bit; shown signed by the inspector), 3 per triangle.
- Totals: guardian 76,802 vertices / 197,964 indices; largest mesh 7,794 vertices / 21,765 indices. Jungle per BSP in §5.9 (largest mesh 6,984 vertices).
- `compression info[]` (one per definition mesh): `compression flags` (`compressed position`, `compressed texcoord`; = both), then `position bounds 0`, `position bounds 1`, `texcoord bounds 0`, `texcoord bounds 1`. The tag's own explanation says the labels are wrong and the real order is x0,x1,y0,y1,z0,z1; guardian `compression info[0]` read that way gives a box centre (2.537, 0.095, −1.03) = definition 0's `bounding sphere center` (2.5372572, 0.09488064, −1.0285398), confirming it. The raw vertices are already decompressed, so this block is not needed to draw from `per mesh temporary`.
- `per mesh mopp[]`: `mopp code` data + `mopp reorder table[]` (collision); present on every mesh (192 bytes on guardian mesh 0, 8,752 on mesh 213).
- `per_mesh_prt_data[]`: `mesh pca data` (data), `per instance prt data[]` (0). 0 bytes on `No PRT` meshes; on `PRT Ambient` meshes exactly 12 bytes per raw vertex (J000 meshes 2, 7, 9, 12, 15, 20, 24: 3672/306, 4968/414, …). Decoded `J000 per_mesh_prt_data[2]`: three identical little-endian floats per vertex, range 0.0011 … 0.2820947.
- `user data[]`: J000 has 13 (= its 13 `PRT Ambient` meshes), each `data type` `PRT Info`, `data count` 1, `data size` 20, 20 bytes (`03 00 00 00 00 00 00 00 01 00 00 00 00…`); guardian 0.
- `api resource`: null. `resource interface/tag_resources`: null.

#### A.5.7 `materials[]` (36 bytes) `[tag]`

Fields: `render method` (tag ref), `properties[]` { `type` (short enum: `lightmap resolution`, `lightmap power`, `lightmap half life`, `lightmap diffuse scale`, `lightmap photon fidelity`, `lightmap translucency tint color`, `lightmap transparency override`, `lightmap additive transparency`, `lightmap ignore default res scale`), `int-value`, `long-value`, `real-value` }, `imported material index` (long), `breakable surface index` (char).

Render-method group histogram (by reference extension):

| | `shader` | `shader_terrain` | `shader_foliage` | `shader_water` | `shader_halogram` | total |
|---|---|---|---|---|---|---|
| guardian | 78 | 9 | 0 | 0 | 1 | 88 |
| jungle 000 | 20 | 2 | 3 | 2 | 1 | 28 |
| jungle 010 | 31 | 2 | 4 | 2 | 1 | 40 |
| jungle 030 | 60 | 2 | 4 | 2 | 0 | 68 |
| jungle 050 | 78 | 1 | 4 | 2 | 0 | 85 |
| jungle, 13 BSPs | 310 | 17 | 38 | 13 | 5 | 383 |

No `shader_decal`, `shader_custom` or other group is referenced by these sbsp materials. Parts by (material group, `part type`): guardian `shader` 2 ×438 / 4 ×31 / 5 ×42, `shader_terrain` 2 ×77, `shader_halogram` 2 ×8; jungle `shader` 2 ×1110 / 4 ×324 / 5 ×3, `shader_foliage` 2 ×79, `shader_terrain` 2 ×90, `shader_water` 3 ×30 / 2 ×19, `shader_halogram` 3 ×5. Guardian `properties` counts: 0 ×42, 1 ×42, 3 ×2, 4 ×2.

The Lbsp has no materials block; its parts' `render method index` values equal the sbsp's, so they index the sbsp `materials` `[tag: parts identical; target inferred]`.

#### A.5.8 "Large BSP" variants `[tag: survey of all 143 kit sbsps, `all_sbsp_survey.txt`]`

| `import version` | count | layout |
|---|---|---|
| 3, 4, 6, 7, 8 | 135 (incl. guardian = 8, jungle = 7) | no `large structure surfaces`, no `large collision bsp`, no `visible name`, no `cache_file_resources` field at all |
| 12 | 8: `levels\multi\s3d_{sky_bridgenew, avalanche, lockout, reactor, powerhouse, waterfall, turf, edge}` | has those fields |

In all 8 version-12 tags `structure surfaces` = 0 and `large structure surfaces` > 0 (11,271 … 30,379). `raw_items/large collision bsp` = 1 with `collision bsp` = 0 in 4 of them (sky_bridgenew, avalanche, reactor, powerhouse); the other 4 have `collision bsp` = 1, `large collision bsp` = 0. No flag marks a tag as "large" (root `flags` has the single option `lightmap compressed`, = 0): it is only which block is filled. These tags are not collision-only: `s3d_avalanche` has `render geometry/meshes` 356 (41 `world` + 315 `rigid`), 668,673 raw vertices (largest mesh 15,604), `instanced geometry instances` 904. Guardian and jungle have nothing of the kind.

#### A.5.9 Per-BSP counts `[tag; from `sv/*.json`]`

| | guardian | 000 | 010 | 015 | 020 | 025 | 030 | 035 | 040 | 045 | 050 | 060 | intro | cortana |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| sbsp `clusters` | 26 | 11 | 17 | 9 | 10 | 14 | 20 | 10 | 6 | 7 | 18 | 5 | 17 | 1 |
| sbsp `materials` | 88 | 28 | 40 | 6 | 23 | 23 | 68 | 24 | 28 | 14 | 85 | 11 | 32 | 1 |
| `instanced geometry instances` | 479 | 829 | 802 | 56 | 374 | 224 | 421 | 211 | 242 | 45 | 833 | 161 | 237 | 0 |
| `instanced geometries definitions` | 212 | 49 | 75 | 13 | 35 | 33 | 107 | 34 | 26 | 10 | 164 | 14 | 38 | 0 |
| `meshes` | 238 | 60 | 92 | 22 | 45 | 47 | 127 | 44 | 32 | 17 | 182 | 19 | 55 | 1 |
| sbsp raw vertices | 76802 | 45562 | 47762 | 4903 | 27255 | 19437 | 65656 | 23543 | 22577 | 7229 | 123847 | 16438 | 33285 | 24 |
| Lbsp raw vertices | 77256 | 46681 | 48780 | 5157 | 27854 | 19776 | 65781 | 23944 | 22911 | 7290 | 125663 | 16736 | 34007 | 24 |
| raw indices (both) | 197964 | 147552 | 167673 | 20883 | 92073 | 68214 | 190347 | 78387 | 70920 | 24678 | 330711 | 51822 | 119949 | 36 |
| instances `per-vertex` | 426 | 430 | 484 | 9 | 207 | 155 | 254 | 119 | 170 | 37 | 376 | 132 | 158 | 0 |
| instances `per-pixel shared` | 51 | 40 | 112 | 46 | 53 | 33 | 90 | 60 | 53 | 8 | 75 | 29 | 49 | 0 |
| instances `single-probe` | 2 | 359 | 206 | 1 | 114 | 36 | 77 | 32 | 19 | 0 | 382 | 0 | 30 | 0 |
| Lbsp `clusters` (index 0 / −1) | 26/0 | 11/0 | 17/0 | 8/1 | 9/1 | 14/0 | 20/0 | 10/0 | 6/0 | 7/0 | 18/0 | 5/0 | 17/0 | 1/0 |
| Lbsp `bsp per-vertex data` | 426 | 430 | 484 | 9 | 207 | 155 | 254 | 119 | 170 | 37 | 376 | 132 | 158 | 0 |
| total `lightprobe data` | 111447 | 540320 | 712414 | 7938 | 298822 | 224619 | 277492 | 188955 | 251863 | 36192 | 327386 | 216966 | 280527 | 0 |
| Lbsp `probes` | 0 | 359 | 206 | 1 | 114 | 36 | 77 | 32 | 19 | 0 | 382 | 0 | 30 | 0 |
| Lbsp `per_instance_lightmap_texcoords` | 51 | 40 | 112 | 46 | 53 | 33 | 90 | 60 | 53 | 8 | 75 | 29 | 49 | 0 |
| its total `texture coordinates` | 12176 | 12225 | 29177 | 10993 | 15706 | 8078 | 35930 | 19317 | 17055 | 1845 | 18690 | 7552 | 12397 | 0 |
| Lbsp meshes with atlas size set (cluster / definition) | 26/37 | 11/12 | 17/29 | 9/11 | 10/16 | 14/15 | 20/42 | 10/17 | 6/16 | 7/6 | 18/29 | 5/8 | 17/17 | 1/0 |
| lightmap atlas (lp w×h×depth) | 1024²×8 | 1024²×8 | 1024²×8 | 256²×8 | 1024²×8 | 1024²×8 | 1024²×8 | 1024²×8 | 1024²×8 | 512²×8 | 1024²×8 | 256²×8 | 1024²×8 | 4²×8 |
| Lbsp `airprobes` | 0 | 4 | 5 | 3 | 5 | 6 | 8 | 4 | 5 | 3 | 12 | 1 | 5 | 0 |
| definition meshes `PRT Ambient` | 0 | 13 | 27 | 1 | 11 | 11 | 17 | 8 | 4 | 0 | 65 | 0 | 9 | 0 |
| water parts | 0 | 3 | 12 | 0 | 3 | 0 | 10 | 0 | 2 | 0 | 4 | 3 | 12 | 0 |

---

### A.6 `scenario_structure_lighting_info` (`stli`) `[tag]`

Field tree (root 52 bytes): `import info checksum` (long; 0 in all 14), `generic light definitions[]` (52 bytes), `generic light instances[]` (40 bytes), `regions[]` (268 bytes: `name` long string, `triangles[]` { `v0`,`v1`,`v2` }), `material info[]` (48 bytes).

- `generic light definitions[]`: `type` (short enum: `omni`, `spot`, `directional`, `ambient`), `flags` (`use near attenuation`, `use far attenuation`), `shape` (`rectangle`, `circle`), `color` (real rgb), `intensity`, `hotspot size`, `hotspot falloff size`, `near attenuation bounds`, `far attenuation bounds`, `aspect`.
- `generic light instances[]`: `definition index` (long), `origin`, `forward`, `up`.
- `material info[]`: `emissive power`, `emissive color`, `emissive quality`, `emissive focus`, `flags` (`use attenuation`, `power per unit area`, `use shader gel`), `attenuation falloff`, `attenuation cutoff`, `frustum blend`, `frustum falloff angle`, `frustum cutoffoff angle`.

| | definitions | instances | regions | material info |
|---|---|---|---|---|
| guardian | 46 (omni 31, spot 15) | 55 | 0 | 94 |
| jungle 000 | 11 (omni 8, spot 3) | 20 | 0 | 32 |
| jungle 010 / 015 / 020 | 6 / 2 / 1 | 13 / 2 / 3 | 0 | 47 / 9 / 28 |
| jungle 025 / 030 / 040 / 045 / 060 / intro / cortana | 0 | 0 | 0 | 29 / 69 / 33 / 18 / 15 / 35 / 1 |
| jungle 035 / 050 | 2 / 1 | 2 / 1 | 0 | 29 / 81 |

`material info` count ≠ sbsp `materials` count (guardian 94 vs 88; J000 32 vs 28); what it is parallel to is unclear. Whether the runtime reads this tag cannot be told from the tag; the fields are light-source descriptions and emissive settings.

---

### A.7 `sky_atm_parameters` and `camera_fx_settings`

Reached from scenario `atmospheric` / `camera effects` and from scenario `camera fx palette[]/cluster camera_fx tag` (jungle: both entries → `jungle_fx`). The sbsp palettes are empty, so no further tags are reached through them.

#### A.7.1 `sky_atm_parameters` `[tag]`

Headers: guardian file version 11199, jungle 11126; streams `tag!`, `want`. The definitions JSON's root `Flags` (`Lock Effects To Nearest Cluster`) is absent from both tags (`get … "Flags"` → "field 'Flags' not found").

Root:

| field | guardian | jungle |
|---|---|---|
| `Fog Bitmap` | `levels\solo\100_citadel\sky\bitmaps\clouds_high_detail_1.bitmap` | NONE |
| `Texture repeat rate` | 6 | 0 |
| `Distance between sheets` | 2 | 0 |
| `Depth fade factor` | 0.02 | 0 |
| `Cluster search radius` | 25 | 8 |
| `Falloff start distance` | 5 | 2 |
| `Distance falloff power` | 2 | 3 |
| `Transparent sort distance` | 100 | 100 |
| `Transparent sort layer` (`invalid`, `pre-pass`, `normal`, `post-pass`) | 0 (`invalid`) | 0 (`invalid`) |
| `atmosphere settings[]` | 1 | 7 |
| `underwater settings[]` | 0 | 9 |

`atmosphere settings[]` (`Flags` options: `Enable Atmosphere`, `Override Real Sun Values`, `Patchy Fog`):

| field | G[0] | J[0] | J[1] | J[2] | J[3] | J[4] | J[5] | J[6] |
|---|---|---|---|---|---|---|---|---|
| `Flags` | 0x7 (all three) | 0x3 | 0x1 | 0x3 | 0x3 | 0x3 | 0x3 | 0x3 |
| `Name` | forest_base | misty_fog | light_fog_and_haze | light_haze | fog_grunt_camp | sky_fog | sky_fog_night | no_fog |
| `Pitch [0 to 90]` | 56 | 58 | 58 | 58 | 58 | 58 | 96 | 58 |
| `Heading [0 to 360]` | 30 | 240 | 240 | 240 | 240 | 240 | 310 | 240 |
| `Color` (r g b) | 0.1686 0.7804 0.5804 | 0.2784 0.3686 0.4118 | 0.9765 0.9412 0.8118 | 0.9765 0.9412 0.8118 | 0.9765 0.9412 0.8118 | 1 0.9765 0.9098 | 0.0902 0.1176 0.251 | 0.9765 0.9412 0.8118 |
| `Intensity` | 0.95 | 0.8 | 2 | 1 | 0.7 | 1.6 | 0.012 | 1 |
| `Sea Level` | −10 | 5 | 0 | 0 | −0.35 | 0 | 0 | 0 |
| `Rayleign Height Scale` | 100 | 10 | 8 | 10 | 200 | 1500 | 50 | 10 |
| `Mie Height Scale` | 25 | 0.6 | 0.5 | 0.7 | 0.5 | 20 | 4.5 | 0.7 |
| `Rayleigh Multiplier` | 0.08 | 0.4 | 0.6 | 0.15 | 0.1 | 0.02 | 0.08 | 0.05 |
| `Mie Multiplier` | 2.5 | 0.05 | 0.05 | 0.05 | 0.2 | 0.02 | 0.2 | 0.01 |
| `Sun Phase Function` | 0.75 | 0.1 | 0.5 | 0.3 | 0.23 | 0.6 | 0 | 0.3 |
| `De-saturation` | 1 | 0.8 | 0.1 | 0.2 | 0.1 | 0.2 | 0.2 | 0.2 |
| `Distance Bias` | −20 | −1 | −4 | −4 | −2 | 0 | 0 | −4 |
| `Max Fog Thickness` | 65535 | 65536 | 65536 | 65536 | 65536 | 65536 | 500000 | 65536 |
| `beta_m`, `beta_p`, `beta_m_theta_prefix`, `beta_p_theta_prefix` | 0 0 0 (all four) | 0 0 0 in all 7 | | | | | | |
| `Sheet density` | 500 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `Full intensity height` | 18.5 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `Half intensity height` | 19.75 | 0 | 0 | 0 | 0 | 0 | 0 | 0 |
| `Wind direction` | 0 0.2 0.1 | 0 0 0 | 0 0 0 | 0 0 0 | 0 0 0 | 0 0 0 | 0 0 0 | 0 0 0 |
| `Weather effect` | NONE | `fx\scenery_fx\weather\rain\rain_light\rain_light_no_occlusion.effect` | NONE | NONE | NONE | NONE | NONE | NONE |
| `runtime effect datum index` (long), `runtime weight` (real) | 0, 0 | 0, 0 in all 7 | | | | | | |

(The spelling `Rayleign` is the tag's.) Guardian has one setting and no scenario `atmosphere` palette entry and no per-cluster assignment (§1.8); how setting 0 gets selected there is not expressed in the tags.

`underwater settings[]` (20 bytes: `Name` string id, `Murkiness` real, `Fog Color` real rgb) — jungle 9: `waterphysics000_a`, `waterphysics000_b`, `waterphysics000_c`, `waterphysics_010_river`, `waterphysics020_a`, `waterphysics030_a`, `waterphysics060_a`, `waterphysics_060b`, `waterphysics050_a`; all `Murkiness` 1, `Fog Color` 0.03137 0.03922 0.01569.

#### A.7.2 `camera_fx_settings` `[tag]`

Headers: guardian file version 9478, `jungle_fx` 11011. Guardian's layout ends at `bling_count`; `jungle_fx` ends at `self_illum_scale`. Neither has `ssao`, `color grading`, `lightshafts` (`get … "ssao/intensity"` → not found). Of the kit's 53 `.camera_fx_settings` tags, 7 have the `ssao` field.

Flag options: `exposure/flags` — `use default (ignore these values)`, `maximum change is relative`, `auto-adjust target`, `bit3`, `fixed`; the other structs' `flags` — `use default (ignore these values)`, `maximum change is relative`, `(unused)`, `bit3`, `fixed` (bling_count: bit 3 = `double sided bling`).

| field | guardian | jungle_fx |
|---|---|---|
| `exposure/flags` | 0x14 auto-adjust target, fixed | 0x14 auto-adjust target, fixed |
| `exposure/exposure` | 0 | 0 |
| `exposure/maximum change` | 0.2 | 0.05 |
| `exposure/blend speed (0-1)` | 0.02 | 0.04 |
| `exposure/minimum` | 1.25 | 0.5 |
| `exposure/maximum` | 2.5 | 3.3 |
| `exposure/auto-exposure screen brightness` | 0.045 | 0.05 |
| `exposure/auto-exposure delay` | 0.0333333 | 0.0333333 |
| `auto_exposure_sensitivity/flags`, `…/sensitivity (0-1)` | 0, 0.2 | 0, 0.5 |
| `auto_exposure_anti_bloom/flags`, `…/anti-bloom (0-1)` | 0, 0 | 0, 0 |
| `bloom_point/flags`, `bloom point`, `maximum change`, `blend speed (0-1)` | 0, 1.5, 1, 1 | 0, 1.2, 0.1, 0.15 |
| `bloom_inherent/flags`, `inherent bloom`, `maximum change`, `blend speed (0-1)` | 0, 0.1, 1, 1 | 0, 0.1, 1, 0.1 |
| `bloom_intensity/flags`, `bloom intensity`, `maximum change`, `blend speed (0-1)` | 0, 0.1, 1, 1 | 0, 0.85, 0.05, 0.25 |
| `bloom_large_color/flags`, `large color` | 0x11 use default, fixed; 1 1 1 | 0x10 fixed; 0.9843 0.5686 0.2235 |
| `bloom_medium_color/flags`, `medium color` | 0x11; 1 1 1 | 0x10 fixed; 0.9725 0.7961 0.4863 |
| `bloom_small_color/flags`, `small color` | 0x11; 1 1 1 | 0x11; 1 1 1 |
| `bling_intensity/flags`, `bling intensity`, `maximum change`, `blend speed (0-1)` | 0, 1, 0.05, 0.25 | 0, 1, 0.05, 0.25 |
| `bling_size/flags`, `bling length`, `maximum change`, `blend speed (0-1)` | 0, 250, 2, 0.25 | 0, 128, 2, 0.25 |
| `bling_angle/flags`, `bling angle`, `maximum change`, `blend speed (0-1)` | 0, 45, 10, 0.1 | 0, 45, 10, 0.1 |
| `bling_count/flags`, `bling spikes` | 0, 3 | 0, 3 |
| `self_illum_preferred/flags`, `preferred exposure`, `maximum change`, `blend speed (0-1)` | field absent | 0x11 use default, fixed; 0, 0.05, 0.25 |
| `self_illum_scale/flags`, `exposure change`, `maximum change`, `blend speed (0-1)` | field absent | 0x11; 0.3, 0.05, 0.25 |
| `ssao`, `color grading`, `lightshafts` | field absent | field absent |

#### A.7.3 Other small tags on the path (fields only) `[tag]`

- `wind` (`wind_guardian.wind`, `jungle.wind`, both 5,082 bytes): `direction`, `speed`, `bend`, `oscillation`, `frequency` (each a `Mapping` function: data 112, 112, 872, 872, 872 bytes in both), `gust size` (guardian 20, jungle 3), `gust noise bitmap` (`shaders\default_bitmaps\bitmaps\random4_warp.bitmap` in both).
- `chocolate_mountain_new`: `per object type settings[]` { `min luminance` } — guardian 1 element, 0.3.
- `structure_seams` (jungle only, 13.9 MB): `version` 2, `errors` 0, `seams[]` 13 (`identifier` 4 longs, `original/original vertices[]`, `final/planes[]`, `points[]`, `triangles[]`, `edges[]`).

---

### A.8 Cubemaps

Scenario `cubemaps[]`: §1.6. sbsp: `clusters[]/cluster cubemaps[]` (def: `cubemap position`, `scenario cubemap index`, `cubemap bitmap index`) has 0 elements in all 171 clusters; instances' `cubemap 0 bitmap index`, `cubemap 1 bitmap index` = 0 and `cubemap blend factor` = 0 on all instances `[tag]`. So no loose tag says which cubemap a cluster or instance uses, and none stores a per-cluster cubemap list.

Cubemap bitmap (`structure bsps[]/cubemap bitmap group reference`) `[tag: guardian_guardian_cubemaps.bitmap]`:

| field | guardian |
|---|---|
| header | `bitm`, group version 7, 294,019 bytes |
| `Usage`, `Flags` | 0 (`Diffuse Map`), 0 |
| `processed pixel data` | 282,624 bytes |
| `bitmaps` (images) | 26 |
| `type` | 2 (`cube map`) ×26 |
| `format` | 16 (`dxt5`) ×26 |
| `width` × `height`, `mipmap count` | [0]: 128 × 128, 2; [1…25]: 32 × 32, 0 |
| `depth` | 1 |
| `flags` | 0x0003 power of two dimensions, compressed |
| `more flags` | 0 (none) |
| `curve` | 1 (`xRGB (gamma about 2.0)`) |
| `pixels offset` | 0, 129024, 135168, … (+6144 each), 276480 |
| `pixels size` | 0 on all 26 |

Pixel data is present and the offsets account for it: 129,024 = 6 faces × (128² + 64² + 32²) DXT5 bytes; 6,144 = 6 × 32²; 129,024 + 25 × 6,144 = 282,624. `extract-bitmap --format dds` → 26 files: `0.dds` 129,152 bytes (legacy `DXT5` FourCC header, 128×128, `mipMapCount` 3, `caps2` 0xFE00 = cube map with all six faces), `1…25.dds` 6,272 bytes each (32×32, `mipMapCount` 1).

Jungle: 10 cubemap bitmap tags (BSPs 000–050), all cube / dxt5; image counts 13, 25, 6, 14, 12, 14, 8, 10, 4, 37 = 143 (scenario block: 144). `mipmap count` goes with size: 128 → 2, 64 → 1, 32 → 0 (so the chain stops at 32), and the three 16 × 16 images in bsp_050 have `mipmap count` 4.

**Scenario cubemap ↔ bitmap image.** Image count and sizes line up with the scenario block: guardian 26 = 26, and image i has the resolution of `cubemaps[i]` (128, then 32 ×25). For jungle, taking the scenario cubemaps whose position falls inside a BSP's cluster `bounds x/y/z`, in scenario order, reproduces that BSP's image size sequence exactly for 000 (13/13), 015 (6/6), 025 (12/12), 045 (4/4), and with 1–2 extra candidates (points inside overlapping cluster boxes of two BSPs) for the others. So image k of a BSP's cubemap bitmap = the k-th scenario cubemap located in that BSP `[inferred; the box test is only approximate, a real point-in-BSP test would be needed to assign every one]`.

---

### A.9 What loose tags lack, and what they carry only for the tools

#### A.9.1 Empty / zero in the loose tags of both levels (looks like cache-build or runtime output)

| tag | field | loose value | how checked |
|---|---|---|---|
| sbsp | `render geometry/api resource` | `pageable_resource [null]` | `inspect --all`, all 143 kit sbsps |
| sbsp | `resource interface/tag_resources` | null; `use resource items` 0 | same |
| sbsp, Lbsp | `meshes[]/vertex buffer indices` | 8 × 0 on every mesh | 14 BSPs, both tags |
| sbsp, Lbsp | `meshes[]/index buffer index`, `index buffer tessellation` | −1, −1 | same |
| sbsp | `decorator sets` | 0 | 14 BSPs |
| sbsp | `decorator instance buffer` (`meshes`, `per mesh temporary`, …) | all 0, `api resource` null | 14 BSPs |
| sbsp | `clusters[]/decorator groups` | 0 | 171 clusters |
| sbsp | `clusters[]/cluster cubemaps` | 0 | 171 clusters |
| sbsp | `clusters[]/runtime first decal index`, `runtime decal cound`; root `runtime decals` | −1, 0; 0 | 171 clusters |
| sbsp | `clusters[]/predicted resources`, `pvs bound object identifiers`, `pvs bound object references` | 0 | 171 clusters |
| sbsp | `clusters[]/atmosphere index`, `camera fx index`, `weather`, `acoustics`, `background sound`, `sound environment` | −1, 0, NONE, NONE, NONE, NONE | 171 clusters |
| sbsp | `sky owner cluster[]/cluster owner` | −1 ×32 | guardian, J000 |
| sbsp | `weather palette`, `atmosphere palette`, `camera fx palette`, `acoustics palette`, `background sound palette`, `sound environment palette` | 0 | 14 BSPs |
| sbsp | `instanced geometry instances[]/runtime subcluster render first bitvector index`, `runtime magic render number` | 0 | all instances, 14 BSPs |
| sbsp | `instanced geometry instances[]/cubemap 0 bitmap index`, `cubemap 1 bitmap index`, `cubemap blend factor`, `fade pixels start`, `fade pixels end` | 0 | all instances |
| sbsp | `markers`, `marker light palette`, `environment objects`, `audibility`, `object fake lightprobes`, `acoustics/ambience/reverb sound clusters`, `leaf map leaves`, `leaf map connections`, `pathfinding data`, `detail objects`, `debug info`, `widget references`, `sound PAS data` | 0 / 0 bytes | 14 BSPs |
| sbsp | `render geometry/per mesh node map`, `per mesh subpart visibility` | 0 | 14 BSPs |
| sbsp | `render geometry/per_instance_lightmap_texcoords[]/texture coordinates` | 0 elements (the block itself has one element per per-pixel instance) | guardian, J000, J050 |
| sbsp | `per mesh temporary[]/raw vertices[]/lightmap texcoord` | (0,0) | guardian, J000 (all vertices) |
| Lbsp | `imported geometry/api resource` | null | 14 BSPs |
| Lbsp | `bsp per-vertex data[]/light probe vertex buffer index` | 0 | 14 BSPs |
| Lbsp | `imported geometry/per_instance_lightmap_texcoords[]/vertex buffer index` | 0 | 14 BSPs |
| sLdT | `per-vertex lightmap BSPs[]` targets | files do not exist | `find -iname "*per_vertex*"` → 0 |
| sLdT | `lightmap BSP's` | 0 (data is in the referenced Lbsp tags) | 43 of 46 kit tags |
| skya | `atmosphere settings[]/beta_m`, `beta_p`, `beta_m_theta_prefix`, `beta_p_theta_prefix` | 0 0 0 | both tags, all 8 settings |
| skya | `atmosphere settings[]/runtime effect datum index`, `runtime weight` | 0 | same |
| bitmap | `xenon processed pixel data`, `xenon bitmaps`, `hardware textures`, `interleaved hardware textures`; `bitmaps[]/hardware format` | 0 bytes, 0, 0, 0; −1 | lightmap + cubemap bitmaps |
| bitmap (cubemaps) | `bitmaps[]/pixels size` | 0 (offsets are set) | guardian cubemaps, 26 images |
| scenario | `structure bsps[]/default instance fade start pixels`, `…end pixels` | 0 | both |
| scenario | `decorators[0]/sets[]/placements[]/runtime bsp index`, `cluster index`, `cluster decorator set index` | −1 | guardian placement 0 |
| render_model (skies) | `render geometry/api resource` | null | 3 sky models |

**Not** empty, contrary to what the names suggest: scenario `zone set pvs` (full cluster PVS bit vectors and sky indices, §1.5); sbsp cluster `mesh index`, `portals`, `instance buckets`; instance `world bounding sphere center/radius`; sbsp `transparent planes`.

#### A.9.2 Present in loose tags, tool-input or tool-intermediate

| tag | data | note |
|---|---|---|
| sbsp, Lbsp, render_model | `render geometry/per mesh temporary[]` (`raw vertices`, `raw indices`, `raw water data`) | the only place the geometry exists in a loose tag |
| Lbsp | `imported geometry` (a second full copy of the BSP geometry, lightmap-parameterised), `parameterized texture width/height` | |
| sbsp, Lbsp | `per mesh mopp[]`, cluster `collision instanced geometry`, instance `bsp_physics[]`, `structure_physics` | collision |
| sbsp | `info` stream in the tag file (`header`: streams `tag!`, `want`, `info`) | import info |
| sbsp | `errors[]` (guardian 4), `materials[]/properties[]` (lightmap resolution etc.), `materials[]/imported material index`, instance `lightmap resolution scale`, `pathfinding policy`, definition `global lightmap resolution scale` | |
| scenario | `structure bsps[]` `size class`, min-luminance reals, lightmapper `flags`; `decorators[0]/brush`, `palette`, `sets[]/placements[]`; `cubemaps[]`, `airprobes[]` positions; `scenario resources`; `editor folders`, `comments` | |
| stli | all of it (light definitions/instances, material emissive settings) | reads as lightmapper input `[inferred from field names]` |
| structure_seams | `seams[]/original/original vertices` | |
| Lbsp | `flags` `relightmapped`, `compression vectors` | |

---

### A.10 Not settled from tags

- What the 8 lp layers and 2 intensity layers each encode, and which `compression vectors` slot scales which layer pair (only counts and per-layer statistics are available here).
- Whether a per-pixel instance samples its definition mesh's Lbsp `lightmap texcoord` or its `per_instance_lightmap_texcoords` element (both are non-zero and differ).
- Meaning of `scenario cluster data[]/bsp checksum` (matches no other checksum).
- How guardian selects `atmosphere settings[0]` with an empty scenario `atmosphere` palette and all cluster assignments −1; and what sbsp `camera fx index` = 0 means with an empty palette.
- Exact scenario-cubemap → bitmap-image assignment for BSPs with overlapping cluster boxes; which cubemap a cluster/instance uses (no loose field).
- What `stli/material info[]` is parallel to (count ≠ sbsp `materials`).
- Whether `default sky` is honoured when `default sky enabled` is clear.
- The byte-order flag: `xbox360 byte order` is set but the data reads little-endian (§4.3) — inferred from statistics, not from a tag field.
