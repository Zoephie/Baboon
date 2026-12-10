# Halo 2 (MCC) — how the game draws a level's world

Round 1 research for the scenario previewer. Covers everything in a world view that is not a placed object.

## 0. Sources, method, marks

| Mark | Meaning |
|---|---|
| `[read]` | Decompiled. `M` = `halo2_tag_test.exe.i64` (MCC, 32-bit, DX11 rasterizer, assert paths `c:\mcc\release\h2\prjh2a2\original\source\…`). `X` = `halo2tagdebug.xbe.i64` (2003 Xbox debug, Bungie symbols). |
| `[tag]` | Seen in a kit tag under `~/Halo/halo2_mcc/tags` (tag and field named), or in a definition under `definitions/halo2_mcc/`. |
| `[inferred]` | Follows from the above but the deciding code was not read. |

- **MCC wins.** The 2003 build has a different layer set and fog model (§1.5); it was used only to name things.
- **Not used:** the 2003 `sapien.exe.i64` was never opened. The MCC `sapien.exe.i64` was offered mid-round, but the attempt to open it was refused by the permission system, so nothing here comes from it.
- MCC function names in this document are either pre-existing names in the database, or names I assigned this round from assert strings and behaviour (75 renamed, database saved). Addresses are authoritative; names are labels.
- Engine helpers: `tag_get(group, index)` = `M 0x460660`; `tag_block_get_element(block, i, size)` = `M 0x45EA30`; assert = `M 0x4156B0(expr, file, line, 1)`.
- Initial values of debug toggles were read from the image's data segment. Globals in `.bss` are zero at start; "never written" means no write xref exists in the database.

Two shipped levels were inspected throughout: **campaign** `scenarios\solo\03a_oldmombasa` (4 BSPs) and **multiplayer** `scenarios\multi\ascension` (1 BSP).

---

## 1. Frame order for a world view

### 1.1 Call chain `[read]`

| Function | M addr | X name / addr | Role |
|---|---|---|---|
| `render_player_window` | `0x69EAD0` | same, `0x59890` | Find camera cluster, sky, fog; clamp far clip; call `render_view` once. |
| `render_structure_find_camera` | `0x69FC10` | same | Camera → cluster + leaf. |
| `structure_get_sky` | `0x529DB0` | `0x11E320` | Cluster → visible sky index, clear colour (§4). |
| `scenario_fog_compute_render_fog` | `0x586F70` | (2003: `scenario_get_atmospheric_fog` + `structure_get_planar_fog`) | Fills the 288-byte `render_fog` (§5). |
| `render_view` | `0x6A0160` | `0x58A40` | Copies camera + fog to globals, prepares sky nodes, lights, visibility, then scene. |
| `rasterizer_render_scene` | `0x90E110` | `0x2F600` | Picks scene type; normal world view is `render_scene(1, 1, hud, bloom, 0, 0, 0)`. |
| `render_scene` | `0x69EEB0` | `0x58DB0` | The ordered passes below. |
| `render_layer_begin / draw / end` | `0x6C5790 / 0x6C5CC0 / 0x6C5EB0` | same | One shader-system layer over a primitive list. |
| `rasterizer_postprocess_scene` | `0x90CCA0` | same | Bloom, screen effects, gamma (§7). |

**MCC differs from 2003 here** `[read]`: `M render_player_window` makes exactly one `render_view` call. The 2003 function also rendered a structure mirror view (`render_structure_find_mirror`) and six dynamic-reflection cube faces; neither call exists in the MCC function. Mirrors are not drawn in MCC.

Frame clear: the window is cleared to `render_fog.clear_color` (+4), which is the sky's `clear color` when the sky has `use clear color`, or the fog colour when fog is fully opaque (§5.3) `[read: 0x586F70, 0x529DB0]`. The clear call itself sits in the window-begin routine `M 0x910F60`, not read `[inferred]`.

### 1.2 Render layers `[read: M 0x6C5790, switch at 0x6C59A6; table g_layer_settings M 0xCC8F30, 25 × 36 bytes]`

`k_number_of_render_layers` = 25. Names are the event strings in `render_layer_begin`.

| # | Name | Target | Clear | Primitive list |
|---|---|---|---|---|
| 0 | none | | | |
| 1 | texture accumulate | 1 (texaccum) | flags 1, colour 0 | 0 camera |
| 2 | overlay | current | | 0 |
| 3 | lightmap (indirect) | current | | 0 |
| 4 | lightmap (specular) | current | | 0 |
| 5 | spherical harmonics PRT | current | | 0 |
| 6 | water alpha masks | current | flags 0x10 | 0 |
| 7 | selfillumination | current | | 0 |
| 8 | env map | current | | 0 |
| 9 | stencil shadows | current | | 2 lightmap shadow |
| 10 | shadow buffer generate | 9 or 10 (chosen from light flags) | | 2 |
| 11 | shadow buffer apply | current | | 1 dynamic light |
| 12 | lightaccum diffuse | current | | 1 |
| 13 | lightaccum specular | current | | 1 |
| 14 | lightaccum albedo | 1 | | 1 |
| 15 | transparent | current | | 0 |
| 16 | fog | current | | 0 |
| 17 | selfibloomination | current | flags 0x10 | 0 |
| 18 | active camo | current | | 0 |
| 19 | active camo stencil modulate | 3 | | 0 |
| 20 | decal | current | | 0 |
| 21 | hologram | current | | 0 |
| 22 | error report | current | | 0 |
| 23 | debug view | current | | 0 |
| 24 | hud | current | | 0 |

The 19-entry `layer` enum in the `shader_template` tag (`texaccum`, `environment map`, … `light albedo`) `[tag]` is **not** this index. A template's postprocessed level of detail carries `available_layer_flags` indexed by the render layer above (bit 15 = transparent, tested as `0x8000` in `M 0x6BD5D0` and `M 0x948F40`) `[read]`. The tag-enum → render-layer mapping happens in template postprocess and was not read.

Target numbers: 1 = texaccum, 3 = depth-as-colour ("target z"), 21 = water reflection, 22 = water refraction, 9/10 = shadow buffers. 1, 21, 22 are `[read]` from use; the rest `[inferred]` from the `shader_pass` texture extern list `[tag]`.

### 1.3 Ordered passes of `render_scene`, scene type 1 `[read: M 0x69EEB0]`

Event names in quotes are the wide strings passed to the profiler.

| # | Step | Call | Notes |
|---|---|---|---|
| 0 | scene begin | `rasterizer_scene_begin 0x90E280`, `render_submit_special_model_groups 0x6BDF20` | Sets pixel constant c16 `zwriteout` = (1, 0, z_far − z_near, 1). |
| 1 | "texaccum" | layer 1 | MRT mode flag = 2 for steps 1–3 when the device supports it (`byte_1B9B7A9`). |
| 2 | "lightmap_indirect" | layer 3 | World lighting. Also writes depth-as-colour (second MRT output). |
| 3 | "sh_prt" | layer 5 | |
| 4 | "environment_map" | layer 8 | |
| 5 | "decal" | layer 20 | Shader-system decal layer. |
| 6 | "decals_alpha_blend_prelight" | `rasterizer_decals_begin(0) 0x92EE30`; `render_visible_clusters_iterate(rasterizer_decals_draw) 0x6B4090 / 0x92F4D0`; end `0x92F780` | Decal layer 0. Gated by `byte_E9534B` (=1). |
| 7 | "lightmap_shadows" | `0x6BB480` | Not read. |
| 8 | "selfillumination" | layer 7 | |
| 9 | "render_lights_new" | `render_lights` | Per light, layers 9–14 through `render_scene_geometry 0x69FB50`. |
| 10 | "decals_alpha_blend" | decal layer 1 | |
| 11 | "overlay" | layer 2 | |
| 12 | decal layers 2, 3, 4, 5, 6 | as step 6 | Double multiply, multiply, max, add, error `[tag: decal group explanation text]`. |
| 13 | "render_sky" | `render_sky 0x6BC5E0` | Only if `render_fog.draw_sky` and not a texture-camera scene. §4. |
| 14 | fog layer | layer 16 | Only draws sections flagged for it, which happens only in planar fog mode (§5.4). |
| 14b | depth target | if MRT: copy; else clear target 3 and re-run layers 3 and 5 into it | Produces the depth texture that fog, patchy fog and water read. |
| 15 | "atmospheric_fog" | `rasterizer_atmospheric_fog_draw 0x934A40` | Full-screen pass. §5.2. |
| 16 | "water" | layer 6, then `render_water 0x6B77A0` | §8. Skipped as a draw when camera immersion flag `disable water` is set. |
| 17 | "patchy_fog" | `rasterizer_patchy_fog_draw(1,1) 0x934AD0` | Here only when the patchy fog tag has `sort behind transparents`. |
| 18 | "lens_flares" | `lights_submit_lens_flares 0x8EE250`, `render_sky_submit_lens_flares 0x6BCD90` | Occlusion tests here only if `byte_EB9D96` = 0; it is 1, so they run at step 23. |
| 19 | "liquids", "weather" | `0x8FC000`, `render_weather 0x6ABA80` | |
| 20 | transparent layer | layer 15 | Primitive-list members only (forced model groups). |
| 21 | "game_engine_render", "contrails" | `0x4B2B90`, `0x6D2450` | |
| 22 | sorted transparents | `rasterizer_transparent_geometry_draw 0x933E40` | Transparent structure and object parts, back to front. §2.5. |
| 23 | occlusion tests | `0x69FD90` | |
| 24 | "fullscreen_patchy_fog" | `rasterizer_patchy_fog_draw(1,1)` | When not `sort behind transparents`. |
| 25 | "selfibloomination" | layer 17 | Only when bloom is on for the window. |
| 26 | lens flares | `lens_flares_draw(0)` | |
| 27 | debug | layer 22 and debug draws | |
| 28 | "draw_first_person" | `0x69D8F0` | Clears depth, draws first-person models. |
| 29 | postprocess | `rasterizer_postprocess_scene 0x90CCA0` | §7. |
| 30 | scene end | `0x90E370` | |

Toggles read as 1 in the image: sky `byte_E95347`, fog `byte_E95348`, patchy fog `byte_E95349`, lens flares `byte_E9534A`, decals `byte_E9534B`, water `byte_EB9D68`, lightmaps `byte_EB9CA4`.

### 1.4 How layers order structure against objects `[read]`

There is no structure-before-objects rule. Both are *visible sections* that feed one primitive list.

1. `render_visible_sections_submit_parts` (`M 0x6CE1F0`) walks every visible section and part, and calls `render_submit_visible_section_part` (`M 0x6BD5D0`).
2. That function picks the shader's template level of detail, reads `available_layer_flags`, then:
   - any bit other than 15 set → add one primitive to list 0, with layer mask = all available layers (`M 0x6BE620` → `0x6CF5D0`);
   - bit 15 set and camera list → add a sorted transparent node (§2.5).
3. `render_layer_draw` walks the list for the current layer (`M 0x6CF780`), builds a 24-byte `rendered_geometry` per primitive and pass, sorts, and renders.
4. Sort within a layer (`rendered_geometry_compare`, `M 0x6CFEC0`; enabled, `byte_EB9E86` = 1): by pass-implementation pointer, then shader index, then geometry kind byte, then vertex-shader classification. It is a state sort; depth is left to the z-buffer.

If a layer is disabled by the debug `render_layer_enable`, primitives draw with the globals `global shader` (`rasterizer\render_layer_disabled.shader` `[tag: globals rasterizer data]`) instead, except layer 3.

MCC uses reversed depth `[read: rasterizer_set_render_state M 0x9206D0; byte_EBBDB0 = 1]`: a requested `LESSEQUAL` becomes `GREATEREQUAL` and depth biases are negated. A GL port can keep conventional depth; it only matters when reading the embedded fog shaders.

### 1.5 Where 2003 differs `[read: X render_scene 0x58DB0]`

2003 order was bumpaccum (2) → texaccum (4) → decals → lightmap indirect (5) / shadow (6) / diffuse (7) → env map (12) → self-illum (10) → lights → sky → fog (22) → transparent (20). MCC has no bumpaccum layer, one lightmap layer, and a different numbering. Do not port the 2003 numbering.

---

## 2. Structure BSP geometry

### 2.1 What is submitted `[read: visibility_collection.cpp M 0x57B070 clusters, 0x57B260 instances, 0x57C0A0 flags]`

| Kind | Source | Section | Notes |
|---|---|---|---|
| Cluster | `sbsp.clusters[i]` (216 bytes) | `clusters[i].cluster data[0].section` (108 bytes) | Flag `0x40`: per-subpart visibility bit vector; a part draws if any of its subparts is visible. |
| Instanced geometry | `sbsp.instanced geometry instances[j]` (88 bytes) → `instanced geometries definitions[def]` (260 bytes) | `definition.render info.render data[0]` | Flag `0x1000`. Level of detail from bounding sphere (instance +60 centre, +72 radius). |

The render-visible section record is 32 bytes (`M 0x1436210`, max 850) `[read]`:

| Offset | Content |
|---|---|
| +0 | pointer to lighting record |
| +12 | flags. `0x40` subpart bits, `0x80` draw in fog layer, `0x100` fog layer is atmospheric-only, `0x200` strips allowed, `0x400` deferred model group, `0x800` depth-bias toggle around the draw, `0x1000` is instance, `0x4000` skip in fog layer and no stencil in layers 1/3. Bits 29–31 = lightmap mode. |
| +16 | render model tag index, −1 for structure |
| +24 | bits 0–3 misc, 4–8 model group, 9–17 section or cluster index, 18–28 lightmap instance index (0x7FF = none), 29–31 geometry kind |
| +30 | alpha byte (255 = opaque) |

### 2.2 Parts, materials, primitive type `[read: M 0x6CF060, 0x6BD5D0, 0x949950]` `[tag: global_geometry_part_block_new, 72 bytes]`

- Part fields used: `type` +0, `flags` +2, `material` +4, `strip start index` +6, `strip length` +8, `first subpart index` +10, `subpart count` +12, `position` +16 (sort centre), `lod mipmap magic number` +44 (≤ 0 → 1.0).
- Part `type`: 0 not drawn, 1 opaque shadow-only, 2 opaque shadow-casting, 3 opaque non-shadowing, 4 transparent, 5 lightmap only. A part draws only if type ≠ 0 and ≠ 5 (`M 0x5DA040`). Types 4 and 5 count as transparent for vertex-node purposes (`M 0x5DA0C0`).
- Shader = `sbsp.materials[part.material].shader` (material is 52 bytes; shader reference at +16). Structure materials also carry `breakable surface index` +48, checked against breakable-surface state before drawing.
- Primitive type: triangle **list** when section flag `0x200` is clear, or the part has flag bit 3 `override triangle list`; otherwise triangle **strip**.
- At load, strip parts have their stitching degenerates rewritten to index `0xFFFF` (strip restart) `[read: tail of geometry_section_build_vertex_buffers M 0x5DA530]`. Drawing the original degenerates gives the same pixels.

### 2.3 Vertex formats `[read: M 0x5DA530, 0x5D9AA0, 0x923F10; declaration table M 0xD708C8, 72 entries × 21 bytes]`

Section vertex buffers are built at load from the section's `raw vertices` (196 bytes each), then the raw block is freed. Buffer count = 3 + one per set bit of `section lighting flags`.

| Stream | Declaration | Content | Raw vertex source |
|---|---|---|---|
| 0 | 1 | position, float3 | `position` |
| 1 | 23 (24 when `compressed texcoord`) | texcoord, float2 | `texcoord` |
| 2 | 25 (26 on a platform switch `M 0x4C5FF0`, not a tag flag) | normal, binormal, tangent, float3 each | same names |
| next, if lighting flag bit 0 `has lm texcoords` | 29 | lightmap UV, float2, bound as attribute `secondary texcoord` | `primary lightmap texcoord` +144 |
| next, if bit 1 `has lm inc. rad.` | 47 | incident radiosity, float3, attribute `incident radiosity` | `primary lightmap incident direction` +152; all-zero becomes (1e-5, 1e-5, 1e-5) |
| next, if bit 2 `has lm colors` | 46 | colour, 3 bytes = value × 255, attribute `color` | `primary lightmap color` +132 |

The 21 vertex attributes, in declaration order `[tag: any vertex_shader's HLSL input list, e.g. rasterizer\vertex_shaders_dx9\lightmap_perpixel_tex_detail, geometry classifications dx9[0]/code]`: position, node indices, node weights, texcoord, normal, binormal, tangent, anisotropic binormal, incident radiosity, secondary texcoord, isq secondary position, isq secondary node indices, isq secondary node weights, isq select, color, tint factor, dsq plane, billboard offset, billboard axis, pca cluster id, pca weights.

Vertex-shader classification `[read: M 0x9213B0]`: geometry classification `worldspace` → classification 0 (`world`), `rigid` → 1, `rigid boned` → 2, `skinned` → max nodes + 2. Clusters are `worldspace`; instanced geometry definitions are `rigid` `[tag: ascension ltmp clusters[0] and poop definitions[0] geometry info]`. That the instance's scale/forward/left/up/position becomes the rigid node matrix is `[inferred]` (the setter `M 0x94A160` was not read).

**For a previewer: read `raw vertices` directly.** In loose tags the vertex buffers are descriptors only; the floats are in `raw vertices` `[tag]`.

### 2.4 Shader, lightmap variant, implementation `[read: rasterizer_visible_section_build_rendered_geometry M 0x9493D0, render_visible_section_get_lightmap_mode M 0x6C2830]`

For each layer the template gives passes; each pass is a `shader_pass` with several *implementations*. The implementation index comes from `rasterizer_shader_get_implementation_index`, then is overridden for some layers:

**Layer 3 (lightmap): implementation = lightmap mode.**

| Mode | Chosen when | Lightmap pass implementation `[tag: shaders\shader_passes\lightmap\lightmap_tex_detail documentation]` |
|---|---|---|
| 0 | Lightmaps available and: any cluster; or an instance whose bucket is loaded and whose `lightmapping policy` (instance +86) is `per-pixel` | 0 "per-pixel" — vertex shader `lightmap_perpixel_*` |
| 1 | Instance with `lightmapping policy` = `per-vertex`; or an object whose render-model checksum matches `scenery object info` | 1 "per-vertex" — `lightmap_pervertex_*` |
| 2 | Object with no lightmap entry in a lightmapped level; or object with a lighting flag when no lightmaps | 2 "dynamic" — `lightmap_dynamic_*` |
| 3 | Everything else, including **all structure geometry when lightmaps are unavailable** | 3 "default lighting" — `lightmap_dynamic_*` with extra constants |
| 4 | Value handled by the switch; no producer found in `0x6C2830` | implementation 4 (deleted from shipped passes per the tag's note) |

`render_lightmaps_available` (`M 0x91F550`) requires all of: enable byte, a lightmap tag, `lightmap groups` count > 0, `groups[0].bitmap group` set, `groups[0].structure checksum` == the sbsp's checksum at sbsp +12, and layer 3 enabled.

**Layer 16 (fog)**: see §5.4. **Layers 18, 19** (active camo): not world.

The previewer already uses implementations 2 and 3 for objects (`src/app/model_preview/h2/shader/layers.rs`). The world adds 0 and 1.

### 2.5 Transparent structure surfaces `[read: M 0x6BD5D0, 0x934300, 0x9336F0, 0x933E40, 0x6BF990]`

- A part whose template has layer bit 15 gets a transparent node (392 bytes, max 1,024 per scene).
- Node sort layer (`M 0x6BD3F0`) from `shader.flags`: `water`+`sort first` → 0, `water` → 1, `sort first` → 2, otherwise 3.
- Node z = −dot(centre − camera position, camera forward) − z-sort offset. Centre = part `position` for clusters, instance centre (+60) for instances.
- Optional plane from `sbsp.transparent planes` (20 bytes: section index, part index, plane), looked up by (section, part × 2 + is-instance) (`M 0x934290`).
- Comparator: sort layer ascending; then, if either node has a plane, the node on the camera's side of the other's plane draws later; otherwise z ascending (far first); then submission order.
- Drawing a node runs **every pass of render layer 15** for that part, through the same section build/render functions as opaque geometry.

### 2.6 Visibility that changes what is drawn

| Input | Field | Effect |
|---|---|---|
| Visible sky | cluster `scenario visible sky index` +122 (signed byte) | Which sky model draws, if any (§4). |
| Fog source | cluster `scenario atmospheric fog index` +123; else cluster `scenario sky index` +120 | §5. |
| Planar fog | cluster `planar fog designator` +124, `visible fog plane index` +125; `sbsp.fog planes` | §5.4. |
| Weather | cluster `weather` +130 → `sbsp.weather palette` | §9. |
| Far clip | `render_fog.view_max_distance` | Camera far plane is pulled in when fog is fully opaque (§5.3). |

---

## 3. Lightmaps

### 3.1 The geometry the game draws is the lightmap tag's `[read: scenario_structure_bsp_merge_lightmap_geometry M 0x410320, scenario.cpp line 1639]`

When a BSP becomes active, if `ltmp.lightmap groups[0].flags` bit 1 is clear and the sbsp checksum (sbsp +12) equals `groups[0].structure checksum`:

- for every sbsp cluster *i*: copy `groups[0].clusters[i]` section info (44 bytes) and geometry block info, and **replace** `sbsp.clusters[i].cluster data` with a copy of `groups[0].clusters[i].cache data`;
- for every sbsp instanced geometry definition *i*: the same from `groups[0].poop definitions[i]`;
- set group flag bit 1 so it runs once.

`[tag]` ascension, cluster 0:

| | sbsp `clusters[0]` | ltmp `lightmap groups[0].clusters[0]` |
|---|---|---|
| raw vertices | 1,479 | 1,695 (split along lightmap seams) |
| strip indices | 3,618 | 3,618 |
| parts / subparts | 12 / 170 | 12 / 170 |
| section lighting flags | none | `has lm texcoords`, `has lm inc. rad.` |
| cluster `checksum from structure` / group `structure checksum` | 268828683 | 268828683 |

So with a matching lightmap, draw the ltmp tag's cluster and poop sections; without one, draw the sbsp's own.

### 3.2 `scenario_structure_lightmap` layout `[tag: definitions/halo2_mcc/scenario_structure_lightmap.json; offsets confirmed against M 0x949950, 0x94A340, 0x94A4D0]`

Root (268 bytes): lightmapper option reals, `lightmap groups` (+128 in memory). Only `groups[0]` is ever read `[read]`.

Group (156 bytes):

| Offset | Field | Element | Use |
|---|---|---|---|
| +0 | `type`, `flags` | | flags bit 1 = "merged" runtime mark |
| +4 | `structure checksum` | | must equal sbsp +12 |
| +8 | `section palette` | 1,024 bytes (256 × ARGB) | not read by the MCC renderer (§3.4) |
| +20 | `writable palettes` | 1,024 bytes | empty in both levels `[tag]` |
| +32 | `bitmap group` | `bitmap` reference | the lightmap textures |
| +48 | `clusters` | 96 bytes: section info, block info, `cache data[0]` = geometry section | replaces sbsp cluster geometry |
| +60 | `cluster render info` | 4 bytes: `bitmap index` (short), `palette index` (byte) | per cluster |
| +72 | `poop definitions` | 96 bytes, as clusters | replaces instanced geometry definition geometry |
| +84 | `lighting environments` | 220 bytes: sample point, 3 × 9 SH coefficients, mean incoming direction, intensity, … | object lighting; next round |
| +96 | `geometry buckets` | 68 bytes: `flags` (bit 0 `incident direction`, bit 1 `color`), `raw vertices` (24 bytes: colour rgb float, incident direction float3), block info, `cache data` | per-vertex streams for instances and scenery |
| +108 | `instance render info` | 4 bytes, as cluster render info | per instance |
| +120 | `instance bucket refs` | 16 bytes: `flags`, `bucket index`, `section offsets` (shorts) | first vertex of the instance in its bucket |
| +132 | `scenery object info` | 12 bytes: unique ID, origin BSP index, type, source, render model checksum | objects; next round |
| +144 | `scenery object bucket refs` | 16 bytes, one section offset per model section | objects |

### 3.3 Binding per draw `[read: rasterizer_visible_section_render M 0x949950; texture bind M 0x918940]`

| Geometry | Lightmap texture | Extra vertex streams |
|---|---|---|
| Cluster | `bitmap group` image `cluster render info[cluster].bitmap index` | none beyond the section's own lightmap UV and incident-radiosity buffers |
| Instance | image `instance render info[instance].bitmap index` | incident direction: bucket `instance bucket refs[instance].bucket index`, when bucket flag bit 0, as declaration 47 at byte offset 12 × `section offsets[0]`; colour: bucket buffer 1 when flag bit 1, offset = element size × `section offsets[0]` |
| No lightmap, or index −1 | `rasterizer\default_2d.bitmap` (globals `rasterizer data` `default 2D`) | none |

The texture reaches the pass through texture extern 11 `LIGHTMAP` `[tag: lightmap_tex_detail implementations[0].textures[3]]`.

`[tag]` instance example, ascension: `instance render info[0]` = bitmap 6, `instance bucket refs[0]` = bucket 0 with one section offset; `geometry buckets[0]` flags = `incident direction`, 172 raw vertices.

### 3.4 Bitmap format and palettes

- `[tag]` Both levels ship **true-colour** lightmaps: every image is `a8r8g8b8`, no mipmaps, one image per cluster or instance. Ascension: 34 images, 32×32 to 256×512. 03a `earthcity_1`: 541 images. The group named `…_lightmap_truecolor_bitmaps` (03a cinematic BSP) has the same format as `…_lightmap_bitmaps`.
- `[read]` The renderer does no palette lookup. `palette index` only sets a local flag that would switch stage 3 to point filtering if `byte_1028D48` were set; that byte has no write xref, so it is always 0. `section palette` has no reader in the draw path.
- Open: whether any shipped MCC kit level still has palettised (`p8`) lightmap images. Only two levels were checked.

### 3.5 Sampling and decoding `[tag: lightmap_tex_detail pixel shader code[UNUSED] (combiner listing) and rasterizer\pixel_shaders_dx9\shaders_shader_passes_lightmap_lightmap_tex_detail_{0,1}.psh; vertex shader lightmap_perpixel_tex_detail]`

Vertex shader, world classification, implementation 0:

| Output | Value |
|---|---|
| position | position · c[0..3] |
| T0, T1, T2 | texcoord × c[172].xy + c[172].zw, then × c[18+n].xy + c[18+n].zw for base_map (n=0), detail_map (1), bump_map (2) |
| T3 | lightmap UV, unmodified |
| D1.xyz | incident radiosity rotated into tangent space (·tangent, ·binormal, ·normal), normalised, × 0.5 + 0.5 |
| D1.w | length of the incident radiosity vector ("accuracy") |
| D0.xyz | constant vector c[6] rotated into tangent space, × 0.5 + 0.5 ("eye vector") |

Pixel stage, implementation 0 (T0 = texaccum sample, T1 = detail, T2 = bump normal N, T3 = lightmap colour c, L = D1, a = D1.w):

```
bumped   = c + c * a * (N·L − L.z)                 // N, L expanded from [0,1] to [−1,1]
diffuse  = 2 * (bumped * (2 * T0.rgb * T1.rgb))
s        = 2 * ((N·L)*(N·E) − ½*(L·E))
power    = by $lightmap_type: 0 none → 0; 1 default → s^8; 2 dull → s^2; 3 shiny → 2*(s^8 − ½)
specmask = lightmap_specular_brightness * (2a − 1) * T0.a * T0.a
specular = 2 * power * (2 * (2 * specular_color * c) * specmask)      // none → 0
color    = diffuse + specular
alpha    = 2 * dot(bumped, 192/255) * T0.a          // env-map attenuation
```

This is a hand reduction of the 2003 combiner listing; the `.psh` file is what runs and is the text to translate. The listing's own comment calls the specular mask "detail × base_map", while its statements square the texaccum alpha as written above.

Implementation 1 is the same with c from the vertex colour and L from texcoord 3.

Facts that matter for a port:
- The lightmap texel is used as stored, no colour scale constant; the ×2 is in the combine.
- The directional ("bump") term uses the per-vertex incident radiosity direction, not a second texture.
- Lightmap alpha is not read.
- Combines happen on stored values (no sRGB decode), as elsewhere in this engine.

### 3.6 No lightmap `[read]`

When `render_lightmaps_available` is false: all structure sections get mode 3 → implementation 3; the `LIGHTMAP` extern is `default_2d`; geometry is the sbsp's own sections with three vertex buffers. Which lighting constants the structure receives in mode 3 was not traced (§13).

### 3.7 Do loose tags hold everything?

| Data | In loose kit tags? | Evidence |
|---|---|---|
| Lightmapped cluster and instance geometry, with UVs and incident directions | Yes, as `raw vertices` | `[tag]` ltmp `clusters[0].cache data[0].geometry.raw vertices[0]`: lightmap texcoord (0.152, 0.920), incident direction (0.453, 0.392, 0.218) |
| Lightmap images | Yes | `[tag]` `processed pixel data` 15.6 MB (ascension), 85.3 MB (03a ec1) |
| Per-cluster / per-instance image index | Yes | `[tag]` render info blocks populated |
| Bucket per-vertex data | Yes, as `raw vertices`; `cache data` is empty | `[tag]` ascension `geometry buckets[0]`: 172 raw vertices, `cache data` 0 elements |
| Hardware vertex buffers | No (built at load) | `[read]` `M 0x5DA530` |

Open: the draw path returns "no stream" when a bucket's `cache data` is empty (`M 0x94A4D0`). Whether the tag build fills bucket `cache data` from raw vertices at load was not confirmed. It does not affect a previewer that reads raw vertices.

---

## 4. Sky

### 4.1 Tag `[tag: definitions/halo2_mcc/sky.json, 220 bytes]`

| Offset | Field | Used by |
|---|---|---|
| +0 | `render model` | sky draw |
| +16 | `animation graph` | no reader found in `render_sky.cpp` (§4.4) |
| +32 | `flags`: fixed in worldspace, depreciated, sky casts light from below, disable sky in lightmaps, fog only affects containing clusters, use clear color | postprocess, clear colour |
| +36 | `render model scale` | sky matrix |
| +40 | `movement scale` | sky matrix |
| +44 | `cubemap` | not traced |
| +56 / +72 | `indoor ambient color` / `outdoor ambient color` | object lighting; not traced |
| +88 | `fog spread distance` | §5.1 |
| +92 / +104 / +116 | `atmospheric fog`, `secondary fog`, `sky fog` blocks | §5.1 |
| +128 | `patchy fog` block (88 bytes) | §5.5 |
| +140..+152 | bloom override: `amount`, `threshold`, `brightness`, `gamma power` | §7 |
| +156 | `lights` (72 bytes: direction, lens flare, fog cones, radiosity) | lens flares; lightmapper |
| +168 | `global sky rotation` | sky matrix |
| +172 | `shader functions` (36 bytes) | each function value forced to 1.0 at draw |
| +184 | `animations` | no reader found |
| +208 | `clear color` | frame clear when `use clear color` |

Postprocess `[read: sky_block_postprocess M 0x547340]`: if `fixed in worldspace` → `movement scale` = 0 and `render model scale` = 1. Otherwise `movement scale` 0 → 1.0, `render model scale` 0 → 0.03.

### 4.2 Which sky `[read: structure_get_sky M 0x529DB0; scenario_get_sky_definition M 0x410BE0]`

1. index = camera cluster's `scenario visible sky index` (+122).
2. If −1 and scenario flag `always draw sky` is set and `skies` is non-empty → index 0.
3. sky = `scenario.skies[index].sky`. No sky, or sky without a render model → no sky drawn.
4. If the sky has `use clear color`, the frame clear colour is its `clear color`.
5. Fog can still cancel the sky: sky fog alpha ≥ 1 sets `draw_sky` false (§5.3).

One sky draws per view. `sbsp.sky owner cluster` is not read by the draw path.

### 4.3 Drawing `[read: render_sky M 0x6BC5E0, render_sky_build_matrices M 0x6BC990, rasterizer_sky_draw M 0x948F40; X render_sky 0x10AEB0 agrees on the matrix]`

- **When**: step 13 — after all opaque layers, lights, overlay and decals; before fog, water and transparents.
- **Matrix**: root = scale `render model scale`; forward from yaw r = `global sky rotation` with zero pitch; the up axis is a global vector taken to be world up `[inferred]`; translation = camera position × `movement scale`. Each node = root × model node default pose. So `movement scale` 1 keeps the sky centred on the camera and 0 fixes it in the world.
  - `[tag]` 28 of 50 kit skies have `movement scale` = −1, which the code uses as written (sky centre at −camera). With scales of 100–1000 the parallax is small. Reported as read, not corrected.
- **State**: cull none, depth write off, clipping on. Depth test is whatever each pass sets.
- **What draws**: every part of every region's chosen section whose type is drawn and not shadow-only, whose shader's template (level of detail 0) has layer bit 15. For each, **all passes of render layer 15, implementation 0**. Sky shaders use the `shader_templates\transparent\sky_*` templates `[tag]`. Parts whose shaders lack the transparent layer do not draw.
- Sky node count is capped at 32; a mismatch with the prepared matrices disables the sky for the frame.

### 4.4 Negatives

- No animation sampling: `render_sky_prepare_for_window` (`M 0x6BCBF0`) builds node matrices from the render model's default orientations only (`M 0x4C6B90`, `0x4C6D70`). Checked by reading the six functions that reference `render_sky.cpp`; two small ones (`0x6BC7E0`, `0x6BC8C0`) were not read.
- No sky-specific projection or depth trick was seen; the sky uses the view's projection.

---

## 5. Fog and atmosphere

### 5.1 Sources and per-cluster blending `[read: scenario_fog_gather_atmospheric M 0x581880, cluster queue M 0x5834F0, sky accumulate M 0x584600]`

1. Build a queue of clusters near the camera with a distance each (camera's own cluster = 0; up to 512).
2. For each cluster choose a source:
   - `scenario atmospheric fog index` (+123) ≠ −1 → `scenario.atmospheric fog palette[index]` (256 bytes), after `mixers` are applied (two mixers at most, each naming another palette entry and a scenario interpolator);
   - otherwise the cluster's sky (`scenario sky index` +120): `atmospheric fog[0]`, `secondary fog[0]`, `sky fog[0]`;
   - neither → contributes "no fog".
3. weight = clamp(1 − distance / spread, 0, 1). spread = palette `spread distance` or sky `fog spread distance`; ≤ 0 → 1.0; capped at 10.
4. Accumulate weighted, then normalise by total weight, separately for: atmospheric, secondary, planar override, sky fog, patchy fog, bloom override.

Palette entry fields `[tag]`: primary `color` +4, `maximum density` +24, `start distance` +28, `opaque distance` +32; secondary the same at +36, +52, +56, +60; planar override `planar color` +68, `planar max density` +80, `planar override amount` +84, `planar min distance bias` +88; patchy `patchy color` +136, `patchy density` +160, `patchy distance` +168, `patchy fog` +208; bloom `amount` +236, `threshold` +240, `brightness` +244, `gamma power` +248; `camera immersion flags` +252 (taken from the camera's own cluster only).

`camera immersion flags`: disable atmospheric fog, disable secondary fog, disable planar fog, invert planar fog priorities, disable water `[tag]`. The first three zero the matching max density (`M 0x5812C0`).

### 5.2 `render_fog` result `[read: field names from the fog report M 0x586000]`

| Offset | Field |
|---|---|
| +0 | fog mode |
| +4 | clear colour |
| +16 / +17 | draw sky / draw sky fog |
| +20 / +24 | view max distance / valid |
| +28, +40, +44, +48 | atmospheric colour, max density, min distance, max distance |
| +52, +64, +68, +72 | secondary colour, max density, min, max |
| +88, +92, +104 | sky fog on, sky fog colour, sky fog alpha |
| +108, +152 | patchy fog tag, "sort behind transparents" |
| +156 | planar fog tag |
| +160, +172, +176, +180 | planar colour, max density, max distance, max depth |
| +184 / +188 | planar min / max atmospheric depth |
| +196 | planar eye offset scale |
| +200..+220 | planar override colour, density, min distance bias, amount |
| +224..+236 | bloom override amount, threshold, brightness, gamma power |
| +240 | camera immersion flags |
| +244, +260 | fog plane, valid |
| +264, +268, +272 | eye distance to plane, eye density, planar min distance |
| +276 | planar separate mode |
| +280 / +284 | atmospheric-planar blend / atmospheric-secondary blend |

Mode (`render_fog_choose_mode`, `M 0x584C00`): 0 none; 1 atmospheric (any atmospheric or secondary density, no planar); 2 sky fog only; 3 planar; 4 and 5 = planar fog that fully covers the eye, folded into the atmospheric or secondary slot.

### 5.3 Effects on sky, clear colour, far clip `[read: M 0x586F70, 0x69EAD0]`

- Sky visible and sky fog alpha ≥ 1 → clear colour = sky fog colour, sky not drawn.
- Sky visible otherwise → sky drawn; sky fog drawn if alpha > 0.
- No sky, no planar fog, and atmospheric or secondary max density = 1 → clear colour = that fog colour (or the blend below); `view max distance` = its max distance; the camera far plane is reduced to it when it lies between near and far.
- Both at density 1: weights A = (1 − (1−a)·D₂)·D₁ and S = (1 − a·D₁)·D₂ with a = atmospheric-secondary blend; clear = clamp(colour₁·A + colour₂·S); distance = the larger max distance.

### 5.4 Where fog is applied

**Not in the world vertex shaders.** The lightmap vertex shader has no fog term `[tag: §3.5 listing]`. Two mechanisms:

**A. Full-screen atmospheric pass** — modes 1, 4, 5 `[read: rasterizer_atmospheric_fog_draw M 0x934A40, setup M 0x934550, texcoords M 0x934410]`

- Inputs: stage 0 = depth-as-colour target (point, clamp); stage 2 = `rasterizer\gradients.bitmap` (linear, clamp) `[tag: globals rasterizer data gradients]`.
- State: depth test off, no depth write, cull none; blend source = BLENDFACTOR, destination = INVSRCALPHA (premultiplied "over").
- Constants: c0 = (atmospheric colour × density, density); c1 = same for secondary; c2 = (sky fog colour, alpha); all clamped to [0, 1].
- Texcoord 2 = (z_far / (max₁ − min₁), 0, −min₁ / (max₁ − min₁)); texcoord 3 the same for secondary; denominators floored at 1e-4.
- Pixel shader = embedded fog shader 0, decoded from its bytecode:

```
depth = d.r + d.g/256 + d.b/65536            // fraction of the far distance
u = depth * z_far/(max1−min1) − min1/(max1−min1)
v = depth * z_far/(max2−min2) − min2/(max2−min2)
g = gradients(u, v)
fog = c0 * g.b + c1 * g.a
out = lerp(fog, c2, depth³)
```

**B. Sky fog only** — modes 2 and 3 `[read: M 0x934900]`: full-screen quad with depth test on (`LESSEQUAL`), output = c0 = (sky fog colour, alpha) (embedded shader 8). It covers only pixels at the far plane, i.e. the sky.

**C. Per-geometry fog layer** — mode 3 only `[read: M 0x57C0A0, 0x9493D0]` `[tag: shaders\shader_passes\fog\fog_planar, 4 implementations]`

- A section gets flag `0x80` (draw in layer 16) only when the mode is 3, and either planar separate mode is off or the cluster's visibility word has bit `0x400`. That bit is taken to mean "cluster inside the fog volume" `[inferred]`.
- It also gets `0x100` when the eye is above the plane (eye density 0), the cluster lacks bit `0x400`, and the `planar_fog` tag lacks `extend infinitely while visible`.
- Planar separate mode (`render_fog` +276) is set when the mode is 3, eye density and atmospheric-planar blend are both 0, the tag has `render only submerged geometry`, and `byte_EB9FFA` is set `[read: M 0x586F70]`.
- Implementation: `0x100` set → 1 `atmospheric_only`; else 0 `atmospheric_and_planar`; in planar separate mode → 2 `planar_only` (and `0x100` sections skip). Implementation 3 is debug.
- The pass's listing documents the model: with A[x] = Ac·Af + x(1−Af) and P[x] = Pc·Pf + x(1−Pf),
  `F[x] = Ac·Af·(1 − (1−b)·Pf) + Pc·Pf·(1 − b·Af) + x·(1−Af)·(1−Pf)`, b = atmospheric-planar blend. Primary and secondary atmospheric fog mix the same way with a = atmospheric-secondary blend.
- Textures: externs 14 `GLOBAL gradient separate` and 15 `GLOBAL gradient product`. Constants come from the `FOG …` value/colour externs in the `shader_pass` extern list `[tag]`, served by `rasterizer_get_color_extern` `M 0x951B00` / `rasterizer_get_value_extern` `M 0x9525F0` (not read).

Planar inputs `[read: scenario_fog_compute_planar M 0x582AC0]` `[tag: planar_fog, 132 bytes]`:
- d = signed distance of the camera from the fog plane; eye density = clamp(−d / `opaque depth`), snapping to 1 above 0.9999.
- planar min distance = −(max(0, d) × `eye offset scale` / `opaque distance`) + override bias × override amount.
- atmospheric-planar blend = clamp((d − depth₀) / (depth₁ − depth₀)) from `atmospheric-planar depth`.
- The plane comes from `sbsp.fog planes` (24 bytes: `scenario planar fog index`, `plane`, `flags`, `priority`) via the cluster's designator; the tag from `scenario.planar fog palette`. Selection among several planes (`scenario_fog_gather_planar` `M 0x583820`) was not read.

### 5.5 Patchy fog `[read: rasterizer_patchy_fog_draw M 0x934AD0; embedded fog shaders 1–7]`

- Source: palette entry or sky `patchy fog` block, or the `planar_fog` tag's `patchy fog` block when submerged; tag group `patchy_fog`.
- Drawn only when a patchy fog tag is set and its density > 0: two full-screen passes (build noise layers, then composite against the depth texture).
- Composite shaders read depth as above, a layer texture, `patchy_color`, `min_density`, `max_density` and, in two variants, `layer_depths`.
- Position in the frame: step 17 or 24, by the tag's `sort behind transparents` flag.
- Layer animation (`M 0x9353F0`, `0x936390`) was not read.

---

## 6. Level inputs the rest of the frame reads (list only)

- `scenario.skies`, `structure bsps` (sbsp + ltmp + `default sky`), `atmospheric fog palette`, `planar fog palette`, `interpolators`, `screen effect references`, `decorators`, `decorator palette`, `decals` + `decal palette`, `weather palette`, `scenario cluster data`, `structure bsp lighting` (SH lighting points), `global lighting`, `bsp switch trigger volumes`, `light volumes` + palette, scenario `flags` (`always draw sky`).
- `sbsp`: `clusters` (sky, fog, weather indices, `transition structure bsp`), `materials`, `instanced geometries definitions` / `instances`, `fog planes`, `weather palette`, `weather polyhedra`, `detail objects`, `transparent planes`, `water definitions`, `runtime decals`, `breakable surfaces`, `precomputed lighting`, `object fake lightprobes`, `cluster portals` (weather fade), `decorators`.
- `ltmp`: everything in §3.2, including `lighting environments` and scenery buckets for objects.
- `sky`: ambient colours, `lights` (direction, lens flare, radiosity), cubemap.
- `globals.rasterizer data`: `gradients`, `default 2D`, `vector normalization`, `distance attenuation`, `glow`, `global shader`, global vertex shaders.

---

## 7. Camera and screen effects

### 7.1 Bloom `[read: rasterizer_postprocess_scene M 0x90CCA0]`

```
threshold = 0.9                                   // dword_EB9EFC
(amount, brightness) = defaults                   // M 0x90C570, two-point table; source not traced
if amount > 0:
    b = clamp((brightness + 1) * amount * 0.5, 0, 1)
    o = render_fog bloom override amount (+224)
    if o > 0:
        threshold = lerp(threshold, override threshold (+228), o)
        b         = lerp(b,         override brightness (+232), o)
    rasterizer_bloom_postprocess(blur 3.992, threshold, b, box 0.25, max 0.0, …)
```

- Override values come from the fog gather (§5.1): the atmospheric fog palette entry's or the sky's `amount / threshold / brightness / gamma power`, weighted by cluster.
- Bloom runs only when requested for the window, which needs a single full-size window (`M 0x91F500`).
- Layer 17 "selfibloomination" (step 25) draws shader-driven bloom sources under the same condition.
- The previewer's `h2/bloom.rs` already covers the bloom pass itself.

### 7.2 Gamma `[read: rasterizer_gamma_brightness_pass M 0x944AC0]`

Last full-screen pass. gamma = default; if override amount > 0 and single full-size window: gamma = lerp(default, override `gamma power`, clamp(amount)); gamma < 0.1 → 1.0. The shader receives (gamma − 1) added to a base constant.

### 7.3 Level-wide screen effects `[read: M 0x90CCA0]` `[tag: scenario_screen_effect_reference_block, 44 bytes]`

For each `scenario.screen effect references` entry with a `screen effect` (`egor`) tag: read its primary and secondary interpolators; if either weight is non-zero, apply the screen effect full-screen with those two weights. 03a has one reference and one interpolator; ascension none `[tag]`. Cinematic crossfade and a second cinematic effect sit just before; not level data.

---

## 8. Water `[read: render_water M 0x6B77A0]` `[tag: global_water_definitions_block, 188 bytes]`

- Only `sbsp.water definitions[0]` is used, and only if `fov` ≠ 0. 03a `earthcity_1` has one; ascension none `[tag]`.
- Shader = definition `shader`. It draws **pass 0 of render layer 3, implementation 0** of that shader's template, as a triangle list over the definition's own `section` geometry.
- Before the draw, by the pass's required texture externs:
  - `GLOBAL water refraction` (extern 20): copy the current frame to target 22, once per scene.
  - `GLOBAL water reflection` (extern 19): clear target 21 to `horizon color`, mirror the camera about z = `height`, and render **only the sky** (`render_sky`) into it.
- Pixel constants: three vectors scaled by `reflection bump scale`, −`refraction bump scale`, `fresnel scale`, built from a time-rotated 2×2.
- Layer 6 "water alpha masks" draws first when any primitive has it.
- Camera immersion flag `disable water` suppresses the draw.
- Parts whose shader has flag `water` only affect transparent sort order (§2.5).
- Not read: water mesh update `M 0x6B84F0`, per-draw setup `M 0x6B8060`, and the remaining fields (`sun spot color`, tints, `sun dir`, `center`, `extents`, `fog near/far`).

Faithful minimum: draw the section with layer 3 pass 0, give it a sky-only planar reflection and a frame copy for refraction.

---

## 9. Structure-attached visuals

| Item | Storage | Game behaviour |
|---|---|---|
| Decorators | `scenario.decorators[0]` (64 bytes): `grid origin`, `cell count per dimension`, `cache blocks` (60 bytes; `cache block data[0]` holds `placements` of 24 bytes, decal and sprite vertices/indices), `groups` (24 bytes), `cells` (24 bytes: 8 child indices, cache block index, group count, group start index). `scenario.decorator palette` → `decorator_set`. | `[read: render_submit_decorators M 0x6BE220]` For each visible cell, each group: set = palette[`decorator set`]; the group's second byte (named `decorator_type` in the definition) indexes the set's block at +20 (24-byte elements); its third byte (named `shader index`) indexes that element's block at +12 (40-byte elements); that element's byte +4 indexes the set's shader references at +0. Added to primitive list 0 with all the shader's layers, with build/render functions chosen by class type (model; floating / projected decal; quads). Lighting comes from each placement's `lightmap color` and compressed light directions `[tag: decorator_placement_block]`. |
| | `[tag]` 03a: 671 cache blocks, 3,244 groups, 1,150 cells in the loose scenario. Ascension: none. Group example: set 1, `floating decal`, 1 decorator, 4 vertices, 6 indices. | The sbsp also has a `decorators` block and reference; which one `M 0x6B0840` returns was not resolved. |
| Scenario decals | `scenario.decals` (16 bytes: type, yaw, pitch, position) + `decal palette` | Loose scenarios keep these in `resources\*.scenario_decals_resource`; both root blocks are empty `[tag]`. Drawn in decal layers 0–6 per visible cluster (§1.3). |
| Runtime decals | `sbsp.runtime decals` (16 opaque bytes) | Empty in both loose BSPs `[tag]`. The only code touching the block is sbsp postprocess `M 0x4C0210`. |
| Weather | cluster `weather` +130 → `sbsp.weather palette` (152 bytes: `weather system`, `wind`, direction, magnitude, scale function) | `[read: render_weather M 0x6ABA80]` Camera cluster's entry at full strength; other visible clusters' entries fade by distance to the connecting portal plane. Not present in either test level `[tag]`. |
| Wind | weather palette `wind` | Not traced. |
| Environment objects | `sbsp.environment objects` (104 bytes) + palette | No renderer reader found. Method: immediate search for displacement 376 near a push of element size 104 over `.text`; zero hits. The fields `scenario object name` and `exported object type` suggest an import-time export to scenery `[inferred]`. Ascension has 3 `[tag]`. |
| Markers | `sbsp.markers` (60 bytes) | No renderer reader found, same method (displacement 340, size 60). |
| Lens flares | sky `lights[].lens flare`; scenario lights | Submitted at step 18, drawn at step 26. |
| Structure lights | none in sbsp; `scenario.light volumes` are placed objects | Next round. |
| Detail objects | `sbsp.detail objects` | Not traced. Ascension has 1 `[tag]`. |
| Mirrors | — | Not drawn in MCC (§1.1). |
| Leaf systems, background sound | — | Not traced; no visual. |

---

## 10. Multiple BSPs `[read: scenario_switch_structure_bsp M 0x411AA0]`

- Exactly one BSP is active: one `global_structure_bsp` pointer and one lightmap pointer. Switching clears both, loads `structure bsps[n].structure bsp` and `.structure lightmap`, runs the geometry merge (§3.1), then sets them. No code path draws two.
- `scenario.structure bsps` element (84 bytes): sbsp reference +16, lightmap reference +32, `flags` (`default sky enabled`) +76, `default sky` +80 `[tag]`.
- `scenario.bsp switch trigger volumes` (14 bytes: trigger volume, source, destination) drive switches. They are generated from specially named trigger volumes during scenario postprocess (warning strings in the image) and are present in the loose 03a scenario (4 entries) `[tag]`.
- Cluster `transition structure bsp` (+132) and `scenario.bsp transition volumes` exist; no drawing tied to them was found. 03a has none `[tag]`.
- The gameplay code that fires a switch was not read.

---

## 11. What loose tags lack

| Data | State in loose tags | Evidence |
|---|---|---|
| Hardware vertex / index buffers | Absent; built at load from raw vertices and strip indices | `[read]` `M 0x5DA530` |
| Shader pass `postprocess definition` | 0 elements; built at load | `[tag]` `lightmap_tex_detail` |
| Lightmap bucket `cache data` | 0 elements | `[tag]` §3.7 |
| `sbsp.runtime decals` | Empty | `[tag]` both levels |
| `sbsp.precomputed lighting` | Empty | `[tag]` both levels |
| `sbsp.lightmaps` (old per-BSP bitmap block) | Empty; superseded by the ltmp tag | `[tag]` |
| Scenario placements (decals, decorators' source, objects) | In `resources\*` child tags | `[tag]` folder listing |
| Lightmap palettes | Present but unused | §3.4 |

Nothing the world draw needs was found to exist only in cache builds, with the bucket question in §13 open.

---

## 12. Shader source map

| Pass | Source in the kit | Selected by |
|---|---|---|
| Any shader-system pass | Vertex: `rasterizer\vertex_shaders_dx9\<name>.vertex_shader`, `geometry classifications dx9[classification]/code` (HLSL). Pixel: `tags\rasterizer\pixel_shaders_dx9\<pass path with separators as _>_<implementation>.psh` (HLSL with `#case` permutations); the readable original is `implementations[i]/pixel shader code[UNUSED]`. | shader → template → layer → pass → implementation |
| World lightmap | `shader_passes\lightmap\lightmap_*`, implementations 0 and 1; vertex shaders `lightmap_perpixel_*`, `lightmap_pervertex_*` | lightmap mode (§2.4) |
| Texaccum, env map, self-illum, overlay, decal layer | same passes as objects, classification 0 or 1 | template |
| Sky | passes of the sky shaders' `shader_templates\transparent\sky_*` templates, layer 15; vertex shaders include `transparent_generic_default_sky`, `transparent_generic_reflection_sky` | §4.3 |
| Planar fog | `shader_passes\fog\fog_planar`, `fog_planar_{0..3}.psh`, vertex shader `fog_planar` | §5.4 |
| Water | `shader_passes\water\*` via the water shader's template; vertex shaders `water*` | §8 |
| Decorators | `shader_passes\lightmap\decorator`, `overlay\decorator_decal*`; vertex shaders `decorator`, `decorator_decal` | already handled |
| Atmospheric fog, sky fog, patchy fog | **No kit source.** Nine compiled pixel shaders embedded in the executable (pointer table `M 0xEBC55C`, sizes `M 0xD7B584`, 628–1,796 bytes). Extracted to `/private/tmp/claude-501/s/040677744439/scratchpad/r1-h2/fogps/` and decoded with a small lister; the logic is in §5.4–5.5. | fog mode |
| Bloom, gamma, screen effects | already handled for bloom; gamma shader is a built-in (`M 0x940ED0(3)`), not read | §7 |

The embedded fog shaders are the one place where bytecode is the only source. Their reflection data names the constants: `fog_atmospheric_color`, `fog_atmospheric_secondary_color`, `fog_sky_color`, `patchy_color`, `min_density`, `max_density`, `layer_depths`, `layers`.

---

## 13. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | Which lighting constants structure geometry gets in lightmap mode 3 (no lightmap). | Read the mode choice and the draw; did not trace the section's lighting record or `M 0x69DC80`. |
| 2 | Does the tag build fill lightmap bucket `cache data` at load? | Saw empty `cache data` in the kit and the draw path's early-out; `M 0x542330` iterates buckets through a geometry-cache call that was not followed. |
| 3 | Template `layer` enum → render-layer index mapping. | Established that runtime flags use render-layer indices; template postprocess not read. |
| 4 | Vertex constant c[6] ("eye vector") and c[5].w in the lightmap vertex shaders: which function sets them, and to what. | Read the shader only. |
| 5 | `GLOBAL gradient separate` / `gradient product` externs: both `gradients.bitmap`, or different images of it? | Saw the externs and the globals reference; binder `M 0x917510` not read. |
| 6 | Planar fog plane selection among several fog planes, flood fill flags, "immersed" cluster bit. | Read the compute step and the section flags; not `M 0x583820`. |
| 7 | Patchy fog layer animation and texture set. | Decoded the shaders; not `M 0x9353F0` / `0x936390`. |
| 8 | Default bloom amount and brightness (two-point table at `dword_1B049B0`, keyed on a per-frame scalar). | Read the lookup; neither the table's source nor the scalar was traced. |
| 9 | Depth-as-colour encoding on the write side (c16 `zwriteout`, MRT output). | Read the constant and the decode in the fog shader; did not read a `.psh` depth output branch end to end. |
| 10 | Sky with `movement scale` −1 (28 of 50 kit skies). | Read both builds' matrix code; both multiply camera position by the field. No correction applied. |
| 11 | Which decorator placement the game uses: `scenario.decorators` or `sbsp.decorators`. | Read the submit loop; `M 0x6B0840` only asserts `current_scenario`. |
| 12 | Any kit level with palettised lightmaps. | Two levels checked, both true colour. |
| 13 | Lightmap mode 4. | No producer in `render_visible_section_get_lightmap_mode`; other writers of the mode bits not searched. |
| 14 | Clear-flag bit meanings in `rasterizer_clear_target` (`M 0x90B350`): 0x1, 0x10, 0x20, 0x40. | Seen in use only. |
| 15 | Environment objects, markers: confirmed unused only by one search method. | Displacement + element-size immediate search; a reader that computes the block address differently would be missed. |
| 16 | "lightmap_shadows" step (`M 0x6BB480`) and `render_lights`. | Listed only. |

---

## Appendix: MCC function index

| Address | Name | Source file (assert path) |
|---|---|---|
| `0x69EAD0` | render_player_window | render\render.cpp |
| `0x6A0160` | render_view | render\render.cpp |
| `0x69EEB0` | render_scene | render\render.cpp |
| `0x69FB50` | render_scene_geometry | render\render.cpp |
| `0x69D8F0` | render_draw_first_person | |
| `0x69FDF0` | render_texture_camera_scene | render\render.cpp |
| `0x90E110` | rasterizer_render_scene | |
| `0x90E280` / `0x90E370` | rasterizer_scene_begin / end | |
| `0x6C5790` / `0x6C5CC0` / `0x6C5EB0` | render_layer_begin / draw / end | render\render_layers.cpp |
| `0x57C0A0` / `0x57B070` / `0x57B260` | visibility_collection_get_section_flags / submit_clusters / submit_instanced_geometry | visibility\visibility_collection.cpp |
| `0x6CE1F0` | render_visible_sections_submit_parts | render\render_section_visibility.cpp |
| `0x6CF060` / `0x6CEC90` / `0x6CEEF0` | render_visible_section_get_part_info / geometry_section / section_info | render\render_section_visibility.cpp |
| `0x6BD5D0` | render_submit_visible_section_part | render\render_submit.cpp |
| `0x6BE620` / `0x6CF5D0` | render_primitive_list_add / add_primitive | render\render_primitive.cpp |
| `0x6CF780` / `0x6CFC80` / `0x6CFEC0` | build_rendered_geometry / render_layer / compare | render\render_primitive.cpp |
| `0x6C2830` | render_visible_section_get_lightmap_mode | render\render_visible_geometry.cpp |
| `0x9493D0` / `0x949950` | rasterizer_visible_section_build_rendered_geometry / render | rasterizer\dx11\rasterizer_dx11_visible_section.cpp |
| `0x94A4D0` / `0x94A340` | lightmap bucket incident-direction / colour buffer | same |
| `0x918940` | pass texture binding (LIGHTMAP extern) | |
| `0x91F550` | render_lightmaps_available | |
| `0x5DA530` / `0x5D9AA0` | geometry_section_build_vertex_buffers / lightmap buffer | geometry\geometry_definitions_new.cpp |
| `0x923E70` / `0x923F10` | vertex declaration get / for section | rasterizer\rasterizer_vertex_definitions.cpp |
| `0x933E40` / `0x934300` / `0x9336F0` / `0x934290` | transparent geometry draw / new node / compare / plane lookup | rasterizer\rasterizer_transparent_geometry.cpp |
| `0x411AA0` / `0x410320` | scenario_switch_structure_bsp / merge lightmap geometry | scenario\scenario.cpp |
| `0x529DB0` / `0x410BE0` / `0x547340` | structure_get_sky / scenario_get_sky_definition / sky postprocess | structures\structures.cpp, scenario\scenario.cpp |
| `0x6BC5E0` / `0x6BCBF0` / `0x6BC990` / `0x6BCD90` | render_sky / prepare / build matrices / submit lens flares | render\render_sky.cpp |
| `0x948F40` | rasterizer_sky_draw | |
| `0x586F70` / `0x581880` / `0x583820` / `0x582AC0` / `0x584C00` / `0x586000` / `0x5873B0` | fog: compute / gather atmospheric / gather planar / compute planar / choose mode / report / bloom override | scenario\scenario_fog.cpp |
| `0x934A40` / `0x934550` / `0x934900` / `0x934AD0` / `0x931DB0` | atmospheric fog draw / setup / sky fog setup / patchy fog draw / set fog pixel shader | rasterizer\rasterizer_fog.cpp, dx11\rasterizer_dx11_fog.cpp |
| `0x6B77A0` | render_water | render\render_water.cpp |
| `0x6ABA80` | render_weather | render\render_weather.cpp |
| `0x6BE220` | render_submit_decorators | render\render_submit.cpp |
| `0x92EE30` / `0x92F4D0` / `0x92F780` | rasterizer_decals_begin / draw / end | rasterizer\dx11\rasterizer_dx11_decals.cpp |
| `0x90CCA0` / `0x90C570` / `0x944AC0` | rasterizer_postprocess_scene / bloom defaults / gamma pass | |
| `0x945310` | rasterizer_fullscreen_pass_draw | rasterizer\dx11\rasterizer_dx11_fullscreen_passes.cpp |
| `0x9206D0` / `0x920760` / `0x90B350` | set render state / set sampler state / clear target | |

2003 Xbox names used for orientation (`X`): `render_frame 0x59BE0`, `render_player_window 0x59890`, `render_view 0x58A40`, `render_scene 0x58DB0`, `render_scene_geometry 0x584C0`, `rasterizer_render_scene 0x2F600`, `render_sky_prepare_for_window 0x10ADE0`, `render_sky 0x10AEB0`, `render_sky_submit_lens_flares 0x10B0A0`, `rasterizer_sky_draw 0x21AB90`, `structure_get_sky 0x11E320`, `scenario_get_atmospheric_fog 0x67880`, `structure_get_planar_fog 0x11E3E0`, `render_adjust_atmospheric_z 0x58360`.
