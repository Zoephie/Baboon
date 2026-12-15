# Round 3 — Halo: Reach (MCC): carry-over items closed

Closes the open items of `1-reach-level.md` (R1) and `2-reach-placed.md` (R2).
Nothing in those reports is repeated unless this round corrects it.

## 0. Sources and marks

| Mark | Meaning |
| --- | --- |
| `[read X:addr]` | decompiled in `haloreach_tag_debug.xex` (Xbox 360 debug, symbols) |
| `[read M:addr]` | decompiled in `reach_tag_test.exe` (MCC game build, the target) |
| `[read D:addr]` | read in the shipping `haloreach.dll` (disassembly, one item only) |
| `[tag]` | kit tag under `~/Halo/haloreach_mcc/tags` |
| `[hlsl]` | kit shader source (`hlsl_include` under `tags/shaders`) |
| `[faux]` | `reach-tool_faux/source` (decompiled MCC `tool.exe`) |
| `[data]` | computed by a script over kit tag data (§6); scripts are in the scratch folder, nothing was written to a repo |
| `[inferred]` | not read; reasoning given |

- Where X and M are both given the MCC body was read and agrees unless a
  difference is stated. **MCC wins** where they differ.
- Hex-Rays fails ("function frame is wrong") on M `calculate_object_creation_bsp_attachment`
  (0x140D30760) and the water renderer's initialiser (0x14080ED20); the first
  was compared by call sequence, the second by disassembly constants.
- Hex-Rays drops stores and xmm arguments in places. One case mattered and was
  settled in disassembly (§4.6, the palette bloom override).
- `tool.exe` was not opened; the tool side is from `[faux]`.
- Tag offsets are MCC offsets with field names from `definitions/haloreach_mcc`.
- 49 functions were named in `reach_tag_test.exe.i64` (appendix B) and saved.
  All databases used this round are closed.

## 1. Cubemap assignment

### 1.1 The checksum

`build_cubemap_position_checksum(position)` `[read X:0x8306E2E0; M: inlined
in 0x140356DF0]` → `fast_checksum_3` `[read X:0x82E9F538, M:0x1401B5750]`,
`[faux memory/crc.cpp:197]`. It is Bob Jenkins' lookup3 final mix over three
words:

```
ix = (int32)(float32(x) * 10.0f)        // truncation toward zero; same for iy, iz
a = b = c = 0xDEADBEEF + 12 + 0x06212010
a += ix ; b += iy ; c += iz
c ^= b; c -= rol(b,14);  a ^= c; a -= rol(c,11);  b ^= a; b -= rol(a,25);
c ^= b; c -= rol(b,16);  a ^= c; a -= rol(c,4);   b ^= a; b -= rol(a,14);
c ^= b; c -= rol(b,24)
checksum = c                             // all arithmetic mod 2^32
registration point.x = (int16)(checksum & 0xFFFF)
registration point.y = (int16)(checksum >> 16)
```

The image for scenario `cubemaps[j]` is the `bitmaps[k]` of
`structure bsps[bsp]/cubemap bitmap group reference` whose
`registration point` equals that pair (two 16-bit compares) `[read
M:0x140356DF0]`.

Verified against stored values `[data]` (`cubesum.py`):

| Level | Scenario cubemaps | Images | Matched |
| --- | --- | --- | --- |
| `forge_halo` | 25 | 25 (one bitmap, BSP 0) | 25 of 25, each image used once |
| `m35` | 121 | 111 over 12 bitmaps | 111 of 121; all 111 images used once; the 10 unmatched cubemaps have no image (one BSP's bitmap tag is absent from the kit) |

An unmatched cubemap is skipped by the engine, so the 10 are correct
behaviour, not misses.

### 1.2 Filling `cluster cubemaps` and `cubemap sample 0`

Who: the engine at BSP connect, game and tool alike (R2 §4.1 stands).
`structure_bsp_build_cubemaps_from_scenario(scenario, sbsp, bsp)` re-read in
MCC `[read M:0x140356DF0]`; it matches R2's 360 reading. Exact rule:

1. Clear every cluster's `cluster cubemaps`. Stop if the BSP has no cubemap
   bitmap.
2. For each scenario `cubemaps[j]`, in index order, whose `manual bsp flags`
   is 0 or has this BSP's bit:
   - find image `k` by §1.1; none → skip the cubemap;
   - points = `cubemap position` (point index 0), then each
     `reference points[i]/reference point` (point index i + 1);
   - per point: BSP leaf at the point → sbsp `leaves[leaf]` → cluster; no
     leaf → the point is dropped;
   - first point of this cubemap in a cluster: append a `cluster cubemaps`
     element {`scenario cubemap index` = j, `cubemap bitmap index` = k} with
     one `reference points` element {point, `point index`}; later points of
     the same cubemap in that cluster append reference points to it;
   - a cubemap that added no element (no point inside this BSP, or blocks
     full) is not a fallback candidate.
3. If at least one cubemap was placed: every cluster still empty gets one
   element — the candidate cubemap whose point is nearest (squared distance)
   to the centre of the cluster `bounds x/y/z` (centre = (0,0,0) if any bound
   is ≥ 1.8e19), with that one reference point.

Limits `[tag definitions]`: 32 `cluster cubemaps` per cluster ("exceeded the
maximum number of cubemaps in a cluster; some will be dropped"), 15 reference
points each, 1024 scenario cubemaps. The builder's own tables hold 255
clusters and 1024 cubemaps.

Instances — `structure_bsp_connect_to_scenario_resources_locked` `[read
M:0x140128A20]` → `c_dynamic_cubemap_sample::update` `[read M:0x14081F390]`:
walk `cluster to instance group spheres` → `instance group to instance
spheres` → instances, each group once. Per instance: cluster = cluster at
`world bounding sphere center`, else the cluster being walked; `cubemap sample
0` = {cluster reference, cluster-cubemap index, reference-point index, `bitmap
index`} of the reference point nearest that centre over all of the cluster's
`cluster cubemaps`. A cluster with no cubemaps leaves the sample NONE.

### 1.3 Draw-time pick and blend (MCC)

| Drawn thing | Image index | Where bound |
| --- | --- | --- |
| structure cluster part | `clusters[c]/cluster cubemaps[0]/cubemap bitmap index` (NONE if the block is empty) | once per cluster in the pass iterator `[read M:0x140809250 → 0x14081F2C0]` |
| structure instance | `instances[i]/cubemap sample 0/bitmap index` | once per instance `[read M:0x14080CE60]` |
| water part | its cluster's `cluster cubemaps[0]` | `[read M:0x14080FF60]` |
| object | its own sample; switches when a reference point in the same cluster is nearer than `(1 − 0.1)²` × the current squared distance | `[read M:0x14081F390]`, R2 §4.2 |

All go through `render_method_submit_dynamic_cubemap(20, index, bsp)`:
texture slot 20, blend weight 1 for structure, default cubemap when the index
is NONE (R2 §4.2). So a cluster part always shows the **first** cubemap listed
for its cluster, i.e. the lowest-numbered scenario cubemap with a point there.

## 2. BSP attachment flags

`can attach to bsp flags` (placement +84) is rebuilt in a tag build each time
a BSP becomes active, before objects are created.

### 2.1 When

| Order in `scenario_modify_zone_activation_internal` `[read X:0x82D1A618 call order]` | What |
| --- | --- |
| `scenario_load_new_bsps`, `scenario_zone_set_fixup_and_build_pvs` | BSPs loaded |
| `scenario_postprocess_new_bsps_after_zone_switch` | BSP connect: cubemaps, decorators, structure-object sync (R2) |
| `scenario_connect_game_resources_to_new_bsps(old, new)` `[read X:0x82D1B290]` | per newly active BSP: `c_scenario_zone_tags_registry::register_bsp_zone_resources_from_game` → game systems' attach procs → `object_placement_attach_resources_to_bsp_zone(scenario, bsp, …)` `[read X:0x82BDB700, M:0x140D31160]` |
| `scenario_connect_game_to_new_bsps` | `object_placement_initialize_for_new_structure_bsp` → objects created (R2 §1.3) |

`object_placement_attach_resources_to_bsp_zone` calls
`scenario_placement_update_bsp_attachment(scenario, 1 << bsp)` unless the
BSP's bit is already in `object_placement_globals->` first dword — the mask of
BSPs whose zone-set objects have been created (cleared on new map, on tag
changes and on zone-set reload; OR'd with the active mask at the end of
`object_placement_create_active_zone_set_objects`) `[read X:0x82BD4928,
0x82BD78D0, 0x82BDA520]`. MCC has the same chain: the proc is slot 5 of the
`object_placement` game-system entry `[read M: table 0x1415B8880]`, and the
registry function has two callers (M:0x14008C4F0, 0x14008DDF0), as on the 360
(zone activation and `scenario_rebuild_active_zone_set`) `[inferred: the two
MCC callers were not read]`.

### 2.2 The rule

`scenario_placement_update_bsp_attachment(scenario, bsp_mask)` `[read
X:0x82BD8250, M:0x140D35650]`:

**Skies first** — for each BSP in `bsp_mask` not yet in the created mask: for
every scenario `skies[k]`, set that BSP's bit in `active on bsps` if some
cluster of the BSP has k as its attached sky index
(`scenario_cluster_get_attached_sky_reference_index`), else clear it. If no
sky got the bit, sky 0 gets it ("didn't find any sky for bsp:%d. (default to
0)").

**Placements without a parent** (`parent id/parent object` = NONE), every
object type:

| `bsp policy` byte | New `can attach to bsp flags` |
| --- | --- |
| 2 `manual bsp placement` | `manual bsp flags` (replaces the stored value) |
| 1 `always placed` | stored value \| sphere mask |
| 0 `default`, type in {biped, vehicle, weapon, equipment, crate, creature, giant} (mask 0x1C0F) | stored value \| sphere mask |
| 0 `default`, other types | stored value \| `1 << object id/origin bsp index` \| sphere mask |

`object id/source` must be 0 or 1 under `default` (assert).

**Sphere mask** — `calculate_object_creation_bsp_attachment(bsp_mask, …)`
`[read X:0x82BD9F68; M:0x140D30760 by call sequence]`:

1. Build the placement data (`object_placement_data_new_from_scenario_object`,
   R2 §1.6) and require `object_placement_allowed_by_game_engine`; either
   failing gives 0.
2. `calculate_object_starting_bounding_sphere` `[read X:0x82BDA130]`:
   `M = matrix(position, forward, up) · scale (if ≠ 0) · node-0 default
   orientation of the object's render model (identity when the object has no
   model or the model has no nodes)`; centre = `M · bounding offset`; radius =
   `bounding radius · scale`. Both from the object definition.
3. `object_placement_find_initial_location_bsp_mask(bsp_mask, centre,
   radius)` `[read X:0x82BDA030]`: a BSP's bit is set when the centre has a
   BSP leaf there (`scenario_leaf_index_from_point` ≠ NONE), **or**
   `object_placement_find_initial_location` succeeds: `collision_bsp_test_sphere`
   on that BSP's collision BSP (flags 0 and 2 set — 5 in MCC) returns at least
   one leaf `[read X:0x82BD9B18, M:0x140D32630]`.

Only the BSPs in `bsp_mask` are tested, so bits accumulate as BSPs load; the
stored value is never cleared for non-manual policies.

**Placements with a parent**, after all the above: flags = own manual flags
(policy 2: `manual bsp flags`; default non-mobile: `1 << origin bsp index`;
else 0) \| the **ultimate parent's** new flags — or the sky's `active on
bsps` when the ultimate parent is a sky (identifier source 4) `[read
X:0x82BD8080, M:0x140D34FC0]`.

### 2.3 For the previewer

For a set `L` of loaded BSPs: compute skies, then parentless placements, then
parented ones, with `bsp_mask` = each BSP of `L`; a placement is a zone-set
candidate when `flags & L ≠ 0` (then R2 §1.4's other tests). The practical
content of the sphere test is "the placement's bounding sphere reaches a leaf
of that BSP"; a centre-in-leaf test plus a sphere-against-collision-BSP test
reproduces it. The internals of `collision_bsp_test_sphere` were not read
(open item 6).

## 3. `stli` lights and lens flares

**The flag is set at tag load.** The `scenario_structure_lighting_info` group
postprocess `[read M:0x1402A6B20]`, `[faux structures/structure_lighting_definitions.cpp:131-143]`,
on every load (editor or not), for every `generic light instances[]`:

- `shader reference index` = NONE (rebuilt for screen-space lights);
- flag `has lens flare` = (`lens flare reference` resolved to a loaded tag).

Per-element postprocess, not for the editor `[faux :87-112, :27-85]`:

| Field | Postprocess |
| --- | --- |
| instance flag `rain volume` | = `light volume distance` > 0 and `light volume intensity scalar` > 0 |
| instance `fade out distance` / `fade start distance` | 255 / 200 when both are 0 |
| instance `bounce light control` | 1.0 the first time (sets `version 1 instances`) |
| definition (first time, sets `light version 1`) | without `use far attenuation`: set it, far bounds = (900, or near max if near attenuation is used and ≥ 900; 4000). `intensity *= 125.78616 · s`, s = 0.025 spot, 0.005 directional, 0.003 omni; sets `invere squared falloff` |
| definition `hotspot falloff speed` | 5.0 when 0 |
| definition attenuation bounds | × 0.01 (centimetres → world units) |
| definition `hotspot size`, `hotspot cutoff size` | spot: degrees → radians; directional: × 0.01 |

Loose kit tags carry the raw values and no `has lens flare` bit because the
reference is unresolved when tool saves them `[tag m35_080: flags 0x2 on all
35 instances, 19 with a flare reference]`, `[inferred for the cause]`.

**How an instance becomes a runtime light.**
`lights_initialize_for_new_structure_bsp(mask)` → per BSP
`lights_add_structure_bsp_marker_lights`, then
`lights_add_max_light_in_lighting_info(bsp)` `[read X:0x82B72C70, 0x82B74B18,
0x82B74BA0; M:0x140D620E0]`, gated by `debug_load_lighting_info_lights`
(static 1 in MCC `[read M:0x142134009]`). An instance is created when

`bungie light type ≠ 0` **or** `rain volume` **or** `has lens flare`:

```
forward' = −up ; up' = (−up) × forward            // instance `up`, `forward`
light = light_new_unattached(`user control` light tag (may be NONE), origin, forward', up', scale 1.0)
light id = build_max_light_unique_id(bsp, instance)
light colour = definition colour × definition intensity      // light_update_max_light
```

R2 §7 said "no tag"; the first argument is the instance's `user control`
reference.

**What each type then does** — `fade_and_process_highest_priority_visible_lights`
dispatch `[read X:0x826A4280]`: screen-space pass takes type 3, the inline
("simple") pass type 2, the re-render pass type 4. Types 0 and 1 match no
pass. A max light is also dropped when the camera is farther than the
instance's `fade out distance` `[read X:0x82B75BB0]`. Inline-light parameters
from the definition `[read X:0x826A4C90]`: range = `far attenuation bounds`,
falloff = `hotspot falloff speed`; non-omni: `cos(hotspot cutoff size / 2)`
and `1 / (cos(hotspot size / 2) − cos(cutoff / 2))` (1 when the difference ≤
1e-4).

**So a type-0 instance with a flare reference shows its flare and lights
nothing.** `c_player_view::submit_attachments` →
`c_lights_view::submit_attachments` calls `light_submit_lens_flares` for every
light in the visible-light list (800 max), with no "produces light" test
`[read X:0x826A3A30, 0x82B7AED0]`. For a max light it tests only the
instance's `lens flare reference` ≠ NONE and calls `lens_flares_create(flare
tag, …)` at the light position — for spot definitions (type 1) moved along the
light's forward by `near attenuation bounds` min. A `light`-tag light uses its
own `Lens Flare` at its markers instead.

## 4. MCC re-reads of R1's 360-only bodies

### 4.1 Structure part iterators — same as 360

`s_visible_structure_part_iterator<…>::iterate_all_parts(reject)` `[read
M:0x140809630 albedo, 0x140809DC0 single pass, 0x140809250 static]`.

Order, per entry of the visible-cluster list (8 bytes: bsp, cluster, cluster
mesh index):

1. BSP has no `materials` → nothing for it.
2. Static pass only, on BSP change: `render_method_submit_set_bsp(bsp)`.
3. Every entry of the visible-instance list (sorted the same way) with this
   (bsp, cluster), in list order; skipped when its fade byte is 0. Per
   instance once: stipple fade = fade byte; compression info; rigid matrix;
   cubemap (§1.3); lighting attributes (R1 §2.5). Then the instance mesh's
   parts in order.
4. The cluster mesh's parts in order (needs `render_structure` and
   `render_cluster_enabled`); stipple 255; cubemap (§1.3).

Part tests (`specialized render` must equal the pass's, 0):

| Pass (z mode, cull, colour writes) | Reject mask | Instance part draws when | Cluster part draws when |
| --- | --- | --- | --- |
| single pass, stage 4 (0, 2, RGBA ×2) | 0x180 | part has `cannot render two pass`, or the instance is flagged single-pass and the part lacks `cannot render single pass render` | only in single-pass-only mode |
| albedo, stage 5 (0, 2, RGBA ×2) | 0x200 | `transparent` → queued (below); else the instance is not flagged single-pass, or the part has `cannot render single pass render` | `transparent` → queued; else always (outside single-pass-only mode) |
| static lighting, stage 9 (1, 2, RGBA) | 0x300 | instance not flagged single-pass, or part has `cannot render single pass render` | always (same) |

- Cluster parts also obey `render_per_vertex_lit_environment` /
  `render_per_pixel_lit_enviroment` by their `per vertex lightmap part` flag.
- The whole single-pass structure pass needs `render_use_single_pass_rendering`
  (static 1) and `render_debug_toggle_default_lightmaps_texaccum` = 0 `[read
  M:0x14080BD50; names from the console table 0x142015738, 0x142015978]`.
- Transparent queueing `[read M:0x140809630]`: `c_transparency_renderer` gets
  the render method's sort layer (byte at rm +90) and a plane/point from
  render geometry `part sorting position[transparent sorting index]`. Cluster
  parts: a negative index is a plane designator (index + 0x8000); a
  non-negative one is used as is with a one-time warning; −1 uses defaults.
  Instance parts: index −1 uses the instance `position`; otherwise the entry
  is transformed by the instance matrix.
- A cluster part flagged `cannot render two pass` draws in **no** opaque pass
  outside single-pass-only mode (rejected by albedo and static, and the
  single-pass iterator skips clusters) — both builds `[read X:0x826F0968,
  M:0x140809DC0]`. R1 §2.3's first table row is true for instance parts only.

Per-part draw — `c_structure_renderer::render_cluster_mesh_part` `[read
M:0x14080ABF0]` and `render_mesh_part` → `render_mesh_part_default` `[read
M:0x14084B960, 0x14084BA50]`: as R1 §2.2/§2.5. Cluster lightmap availability =
pass 2 or 6, default lighting not forced, material group ≠ `rmfl`, Lbsp
present; modifier 2 if the part has `per vertex lightmap part`, else 1. Parts
with `subparts has uberlights info` draw one call per subpart with that
subpart's `analytical light index`; others call
`setup_structure_lighting_for_pass(pass, default sky | 0xFFBEEF00, true)`
first.

The shadow-generate, dynamic-light and z-prepass iterators were not re-read
(open item 2).

### 4.2 Single-pass rule and constants

Decided once per visible instance per frame by the single-pass iterator
`[read X:0x826F0660, M:0x140809DC0]`. Single-pass when all hold:

| Test | Constant / source |
| --- | --- |
| d² ≥ (`g_min_single_pass_rendering_distance` + `world bounding sphere radius`)² | **12.0** in both builds `[read X:0x85208B08, M:0x14205012C]`; MCC console name `render_debug_min_single_pass_rendering_distance` |
| d² > per-instance table entry | `get_single_pass_render_distance`: a half-float table of **squared** distances per (bsp, instance), zeroed at init and raised by `set_single_pass_render_distance(distance)` = max(distance², old) `[read M:0x14040A3A0, 0x14040AE80]`. Zero unless something registers a distance (callers not read) |
| d² > instance `single pass render distance` | the field is compared with the squared distance as stored; 0 in loose tags |
| no decal on the instance | `c_decal_system::has_decal_on_instance` |
| instance not in `scenario_instance_bit_vector` | per-view bit vector |

d = camera to `world bounding sphere center`.

**MCC difference:** `c_performance_throttles::is_single_pass_rendering_only`
is constant false. Its global has one writer, which stores 0 `[read
M:0x140800610; xrefs of 0x144D5E011]`; the 360 derives it from throttles. So
in MCC clusters are always two-pass and only distant instances (and `rmfl`
parts) are single-pass.

Objects `[read M:0x1408819C0]` (closes R2 open 5): a part draws in albedo and
static lighting unless it has `cannot render two pass`; it draws in the
single-pass stage only if it has `cannot render two pass` and lacks `cannot
render single pass render` (and single-pass rendering is enabled). There is no
distance rule for objects. Transparent parts pass the albedo test to be
queued. Z prepass skips a render-method test (`sub_1407F11B0`, not read).

### 4.3 Part flags are rebuilt at BSP connect

`structure_bsp_connect_to_scenario_resources_locked` first runs the part
postprocess on the sbsp render geometry and on the Lbsp `imported geometry`,
both with the sbsp `materials` `[read M:0x140128A20]`. Only the head of that
function was read in MCC (`specialized render` switch and the `rmfl` test,
M:0x1401299D0); it matches the render-model postprocess, from which the rest
of the table is taken `[faux models/render_model_definitions.cpp:60-126]`:

| Output | Rule |
| --- | --- |
| `specialized render` | water surface part → water; `rmfu` → fur; `rmfs` → fur stencil; `rmd ` → decal; shield-only render method → shield; part type 5 → lightmap only; else none; no valid material → fail (1) |
| `transparent` | render-method postprocess blend mode ≠ 0 (never for part type 5) |
| `cannot render two pass` | render method group is `rmfl` |
| `cannot render single pass render` | the render method lacks a compiled pixel shader for entry 20 or 21 |

So the stored part flags in loose tags are not authoritative; the previewer
derives them from the materials.

### 4.4 Vertex streams and the per-vertex lightmap buffer

Slots — `vertex buffer indices[8]` usages `[faux geometry_definitions.h:32-39,
rasterizer_geometry.cpp:33-78]` (closes R1 open 3):

| Slot | Usage | Built when `[faux geometry_definitions.cpp:318-374]` |
| --- | --- | --- |
| 0 | standard | always |
| 1 | **lightmap UV**: `TEXCOORD1`, 2 × unsigned 16-bit normalised, stride 4 | Lbsp geometry only; mesh has no vertex colour, no PRT buffer, not per-instance lit |
| 2 | vertex colour: `TEXCOORD2`, float3 | mesh has `has vertex color` |
| 3 | PRT | otherwise, when PRT data exists |
| 4, 5 | instances, indices | |
| 6, 7 | water (§4.5) | meshes with water parts |

Binding, MCC = 360 `[read M:0x14084BA50]`: stream 0 = slot 0. In passes 2/6
(or lightmap debug), for entry points 3, 13, 14, 18 (mask 0x46008): slot 2 if
set, else (passes 2/6) slot 1. Slot 3 when set. Slots 1 and 2 are never both
built, so "prefer 2" never hides a lightmap UV.

Per-pixel instances `[read M:0x14080CF80]`: the Lbsp geometry's
`per_instance_lightmap_texcoords_vertex_buffer[instance]` buffer (stride 4
asserted) is set as the lightmap-UV stream; the mesh's own slots 1 and 2 must
be unset.

Per-vertex lightmap buffer in MCC:

| Item | Value | Evidence |
| --- | --- | --- |
| Source | Lbsp `clusters[c]` / `instances[i]` → `pervertex block index` → `bsp per-vertex run-time data[]` {vertex buffer index, half `hdr scale`} | `[read M:0x14080ABF0, 0x14080CF80]` |
| Buffer | declaration `lightmap_per_vertex_lightprobe`, stride 4, `ceil(1.5 · N)` elements = 6 bytes per probe, tightly packed | `[faux scenario/scenario_lightmap_definitions.cpp:81-138]` |
| D3D object | created with `D3D11_BIND_SHADER_RESOURCE`; raw view, `DXGI_FORMAT_R32_TYPELESS`, `count · stride / 4` elements | `[faux rasterizer/rasterizer_geometry.cpp:100-128]` |
| Binding | `VSSetShaderResources(17, 1, view)` (context vtable slot 25) | `[read M:0x1408480C0]` |
| Constant | id 0x520005 `per_vertex_lighting_offset` = (`pervertex block offset` as float, hdr scale, 0, 0); instances use offset 0 | `[read M]` |
| Shader | `ByteAddressBuffer per_vertex_lightprobe_buffer` (slot 17); `i = SV_VertexID − offset.x`; `p = int(i · 1.5)`; `Load2(p · 4)` → two dwords; even i: bytes 0–5 of the load are B0..B5; odd i: bytes 2–7 are B0..B5 | `[hlsl templated/lightmap_sampling: fetch_stream; templated/entry_points:934]` |

Byte meanings are R1 §3.4's table. A per-pixel cluster's per-vertex block
holds only `full lightprobe data` (no `converted lightprobe`), so tool gives it
buffer index NONE and the draw path binds nothing: such blocks are inert at
run time (closes R1 open 4) `[faux :96-108]`, `[tag forge_halo_shared block
0: 1911 full, 0 converted]`.

### 4.5 Water in MCC

`c_water_renderer::render_water` `[read M:0x140810560]`, same stage (after
dynamic lights).

| Step | MCC |
| --- | --- |
| Gate | water visible this frame, or camera under water |
| Visibility | a water part list (512 max: cluster, mesh, part) with a per-part visibility test; occlusion-query results of type 6 are collected first (`sub_1408693A0(user, 1 << 6, 1)`) |
| Scene copy | when under water, or `render_water_refraction` (static 1) and some part is visible: scene colour is copied for refraction; PS constant 0x570000 = size of `accum_resolve_camo` (18). Sets "refraction available" |
| Underwater fog | camera under water: explicit shader 58 (`water_ripple` `[tag globals/rasterizer_globals]`), vertex type 19, entry 11; z mode 2, cull 1, RGB writes; one full-screen primitive |
| Tessellation pass | the call for pass 9 survives, but the part function issues **no draw** for entry 15 (`water tessellation`) `[read M:0x140811200]` |
| Shading | `render_parts_for_pass(2, …)`: z mode 0, cull 2 (3 under water), RGB writes only; per part: lightmap textures (`render_method_submit_set_bsp` on BSP change), cluster cubemap, one draw |

Entry point per part `[read M:0x140811200]`, names from the water rmdf
`[tag shaders/water.render_method_definition]` and its renames `[hlsl
water/water]`:

| Lighting of the part's cluster | Refraction available | Entry | Shader body | Blend |
| --- | --- | --- | --- | --- |
| per pixel | yes | 18 `single_pass_per_pixel` | `water_flat_per_pixel` | opaque (0) |
| per pixel | no | 2 `static_default` | `water_flat_blend_per_pixel` | mode 5 (one, inv src alpha) |
| per vertex | yes | 19 `single_pass_per_vertex` | `water_flat_per_vertex` | opaque |
| per vertex | no | 1 `albedo` | `water_flat_blend_per_vertex` | mode 5 |
| per pixel, `render_debug_mode` > 0 | — | 13 | lightmap debug | |

Entry 3 `static_per_pixel` (`water_dense_per_pixel`, the 360's tessellated
path) is never selected in MCC.

Geometry — MCC replaces GPU tessellation by instancing `[read M:0x140811200,
0x1404010E0]`, `[hlsl water/water: s_vertex_type_water_shading, PC_WATER_TESSELLATION]`:

| Stream | Step | Stride | Offset | Content |
| --- | --- | --- | --- | --- |
| 0 = mesh slot 6 buffer | per instance | 168 | 56 · part `index start` | one record per triangle = 3 × {position xyz, texcoord uv, tangent xyz, binormal xyz, lightmap uv, vertex index as float} (14 floats each) |
| 1 = renderer's own buffer | per vertex | 12 | 0 | float3 barycentric weights of the patch vertex |
| 2 = mesh slot 7 buffer | per instance | 24 | 8 · `index start` | 3 × `base texcoord` (float2) |

Drawn as `DrawIndexedInstanced(675 indices, index count / 3 instances)` with
vertex type 18 (`water`): every water triangle is a 225-triangle patch (15
rows `[read M disasm 0x14080F725: row bound 15, index count 675]`). The
vertex shader interpolates the three corners by the barycentrics and displaces
them. Mesh slots 0, 6, 7 must all be set. A per-pixel part binds mesh slot 1
as lightmap UV and sets bool 0x6F0001; a per-vertex part binds the §4.4
buffer.

Loose-tag source `[faux geometry_definitions.cpp:632-760]`: for each water
part, for each index i of the part: vertex = `raw vertices[raw indices[i]]`
(position, texcoord, tangent, binormal, `lightmap texcoord`), and `base
texcoord` = `raw water vertices[raw water indices[water indices start[part] +
(i − index start)]]`. (The faux source stores the 56-byte buffer's index in
`index buffer tessellation`; the game's own builder stores it in slot 6. Only
the game's reading matters for drawing.)

Faithful minimum for a still surface: the "flat" shader for the part's
lighting type, on the untessellated triangles or a subdivided patch; the
"blend" variant when no scene copy is provided.

### 4.6 Camera fx

`c_player_view::setup_camera_fx_parameters` `[read M:0x140838800]`,
`c_camera_fx_values::update` `[read M:0x1407E89C0]`, `choose_valid_parameter`
`[read M:0x1407E7A40]`, `s_real_exposure_parameter::calculate_new_value`
`[read X:0x82732F20, M:0x1407E74D0]`.

- Source chain per parameter, MCC = R1 §7: scripted → rain camera-fx tag
  (while `render_rain` and a rain tag is set) → a tag from the active vision
  state → cluster palette tag → scenario `camera effects` → globals default.
- Palette entry overrides, MCC = 360, verified in disassembly `[read
  M:0x1407E8A74–0x1407E8BA2]`: `force exposure` → exposure = `forced exposure`
  and auto off; `force auto-exposure` → auto on with brightness target read
  from **`forced exposure`** (+24) — `forced auto-exposure screen brightness`
  (+28) is not read (closes R1 open 10: both builds); `override exposure
  bounds` → `exposure min/max`; `override inherent bloom` → `inherent bloom`
  and `bloom intensity`. The bloom override is absent from the Hex-Rays output
  and present in the code.
- Exposure step, **MCC differences**:
  - the measured value is the first half-float of a 1×1 surface taken from a
    ring of 16 (`aux_exposure_0..15`), used only once 3 have been rendered;
    the 360 reads a single surface;
  - `k = min(0.05 · |current − target|, saturate(blend speed / (tick rate /
    30)))`; the 360 uses `blend speed` unscaled;
  - the min/max-history hold spans `seconds × tick rate` samples, clamped to
    1..120.
- `g_exposure.r = 2^(g_exposure_stops + scripted + exposure) × scale` (0.67
  without postprocess settings); self-illum = `2^(self-illum exposure −
  (g_exposure_stops + scripted + exposure))`.

Auto-exposure measure in MCC `[read M:0x1408428C0, 0x1408407D0]`, `[hlsl
postprocess/*]`:

| Step | Explicit shader | From → to | Maths |
| --- | --- | --- | --- |
| 1 | 29 `downsample_2x2` | accum_LDR (15) → accum_LDR_temp (20, ½) | |
| 2 | 159 `downsample_2x2_block_bloom` | 20 → aux_small (25, ¼, RGBA16F) | `c = saturate(scene.rgb) · g_exposure.g`; `I = dot(c, (0.299, 0.587, 0.114))` `[read M:0x14184DBB0]`; out = `min((c · (scale.x · I + scale.y), I) / 4, 8)` |
| 3, 4 | 49 `downsample_4x4_gaussian` ×2 | 25 → 26 → 27 | |
| 5 | 51 `copy` (only if 27 is not 18×11) | 27 → exposure_input (29) | |
| 6 | 35 `exposure_downsample` | 18×11 → aux_exposure_n (1×1) | 32 taps; `w` = green of `auto_exposure_weight` (default bitmap 7); `I = 8 · source.a`; result = `log2(1e-5 + Σw·I / Σw) · s + (Σw·log2(1e-5 + I) / Σw) · (1 − s)`, s = the parameter at tag offset 32 |

So the measure is luma of the exposed scene carried in the **bloom buffer's
alpha**; scene alpha is not read.

### 4.7 Atmosphere — same as 360

| Function | MCC | Result |
| --- | --- | --- |
| `sample_atmosphere` | `[read M:0x140803F60]` | as R1 §5.1. Gate: game-state flag bit 2, scenario `atmosphere globals` set, palette not empty. A dumpling contributes its test weight directly; remainders are `(1 − total) + 1e-4` |
| accumulate | `[read M:0x14089BAE0]` | negative palette index → 0; sums `w`, `w · distance bias`, `w · min fog threshold`, and per block `w · strength` (sky and ground `fog thickness`, fog-light intensity, patchy sheet density). The per-field weights passed on to the block accumulators are xmm arguments Hex-Rays drops; the products are formed right before each call, as on 360 |
| normalise | `[read M:0x14089BFE0]` | total = max(Σw, 1e-4); bias /= total; threshold = `saturate(1 − Σ(w·t)/total)` |
| precalculate | `[read M:0x14089C140, 0x1407FF2D0]` | same seven vectors; `radius_scale = 1/(1.001 − c)`, `c = (\|dir\| − 1)/−0.9`; actual thickness = 0.01·t with `t = max(0, 2(t − 1e-4))` below 2e-4; fog type 0/1/2 |
| LUT constants | `[read M:0x14089BC90]` | identical to R1 §5.3's formulae (K = −log2(0.001), default range 100, +30 rule, 10000 / 0.0001) |
| tag postprocess | `[read M:0x1407FEB40]` | identical to R1 §5.2 (0.0125, −0.45, clamps 1e-4..100 and 0.008..0.038, 0.9, swap rule). Also: a tag whose version byte is 0 or 1 gets its seven patchy-fog scale floats set to 1.0 |

Dumpling weight (closes R1 open 14) — `scenario_dumpling_test_point` `[read
X:0x82F9B1C8, M:0x140355B40]`:

| Case | Weight |
| --- | --- |
| distance² to `center point` > `trivial cull radius squared` | 0 |
| z above max z of all points + `height`, or below min z − `sink` | 0 |
| outside the outer polygon (xy) | 0 |
| inside the inner polygon (xy) | 1 |
| between | `d_outer / (d_inner + d_outer)`, distances to the nearest point of each polygon |

`inner value` / `outer value` are used by rain only (`scenario_dumpling_get_weight`).

Game-state flags (closes R1 open 9) `[read X:0x82662AC8, setter callers]`: all
render game-state flags are set on at every new map (one, at index 6, off) and
only HaloScript changes them (`render_atmosphere_fog`, `render_planar_fog`,
`render_patchy_fog`, `render_ssao`, `render_weather`, motion blur,
antialias blur). A preview treats atmosphere, planar and patchy fog as on.

### 4.8 Smaller re-reads

| Item | MCC |
| --- | --- |
| Instance fade (R1 §2.8) | same: `saturate((D·s − d) / (min(D·s·f, band) + 1e-4))` with f = 0.15, band = 3.0 `[read M:0x140364CF0, 0x1404726E0]` |
| Imposter distance recompute | runs at BSP connect: policy `never` (5) → `max(10, 400·radius)`; else if D < 1e-4 → `max(2·radius·788.13/70, 0) + 1.5` `[read M:0x14022D7E0]` |
| `sub_1408693A0` (R1 open 8) | collects occlusion-query results (`ID3D11DeviceContext::GetData`) for queries whose type bit is in the mask, returning summed pixels; mask 1 before lens flares, 64 for water `[read M:0x1408693A0]`; name not known |

## 5. Targets and render states

### 5.1 Formats

`c_surface_group` picks a format specialisation by `index = 2·base + (group
== accum_LDR ? render_surface_LDR_mode : 0)`; parity 0 → DXGI 10, 1 → DXGI 26
`[read M:0x140849480, 0x140849EB0]`.

| Target | Format in play | Evidence |
| --- | --- | --- |
| `accum_LDR` (15) | **R11G11B10_FLOAT** | `render_surface_LDR_mode` = 1, static, no writer in either build `[read M:0x142056C24, table 0x142015330; D:0x180B44458, table 0x180B40948]`; changeable only through the console variable |
| `accum_resolve_camo` (18), `accum_LDR_temp` (20) | R16G16B16A16_FLOAT | flag 8, parity 0 `[read M: table 0x14205C640 flags 0x29]` |
| `albedo` (16) | R8G8B8A8_UNORM (28) | R1 §1.1 |
| `normal` (17) | R10G10B10A2_UNORM (24) | R1 §1.1 |
| `depth_stencil` (9) | D32_FLOAT_S8X24_UINT (20) | R1 §1.1 |
| bloom chain (22–27), exposure (29–45) | R16G16B16A16_FLOAT | R1 §1.1 |

- The lit scene has no alpha in MCC; nothing reads one (§4.6).
- Depth: the floating-point-z flag is static 1 `[read M:0x142030590]`, so the
  compare is **greater-equal** and depth biases are negated (reversed z). The
  clear value was not read (open item 1).

### 5.2 Mode numbers decoded

MCC packs state into words with D3D11 enum values `[read M:0x1407C9BD0,
0x1407CA8E0, 0x1407CA1D0, 0x1407CA1A0, 0x1407CA560]`; the 360 sets the same
states one by one `[read X:0x82663B50, 0x826644A8, 0x82664AB0]`.

**Z-buffer mode**

| Mode | Test | Write | Compare (MCC, reversed z) | Bias |
| --- | --- | --- | --- | --- |
| 0 | on | on | ≥ (360: ≤) | default |
| 1, 6 | on | off | ≥ | default |
| 2 | off | — | — | |
| 3 / 4 | on | on | ≥ | shadow generate / dynamic-light shadow generate |
| 5 | on | off | ≥ | shadow apply |
| 7 | on | off | ≥ | a separate bias pair |
| 8, 9 | on (360: mode 8 off; both also set hi-z) | off | ≥ | default |
| 10 | on | off | equal | default |
| 11 (MCC only) | on | on | always | default |

**Alpha blend mode** (colour: op, source, destination)

| Mode | Colour | Alpha in MCC |
| --- | --- | --- |
| 0 | off | |
| 1 | add, one, one | same |
| 2 | add, dest colour, zero | dest alpha, zero |
| 3 | add, src alpha, inv src alpha | same |
| 4 | add, dest colour, src colour | blend factor, inv src alpha; MCC sets target 1 to mode 3 |
| 5, 7 | add, one, inv src alpha | same |
| 6 | max, one, one | same |
| 8 | add, dest alpha, one | same |
| 9 | add, src alpha, one | same |
| 10 | add, inv src alpha, src alpha | same |
| 11 / 12 | add, one, zero | blend factor, zero; factor = 1 (11) or 0 (12): alpha kept or zeroed |
| 13 | add, inv src alpha, src alpha | min, one, one |
| 14 | add, blend factor, inv blend factor (360: constant alpha) | same |
| **15** | add, **one, src alpha** → `dst·src.a + src` | same |
| 16 | add, dest colour, one | dest alpha, one |
| 17 | min, one, one | same |

Mode 15 confirms R1's fog blend (`dst · extinction + inscatter`).

**Others**

| State | Decode |
| --- | --- |
| cull mode | 1 none, 2 cull clockwise (D3D11 `CULL_FRONT` with the default clockwise-is-front), 3 cull counter-clockwise `[inferred: the number is passed straight to the D3D field on both builds]` |
| colour write enable (target, mask) | bit 0 R, 1 G, 2 B, 3 A: 15 all, 7 RGB, 0 none |
| stencil 9 (decorators, instance imposters) | always pass; pass → replace; ref 0xA0, write mask 0xA0, read mask 0: stamps bits 7 and 5 |
| stencil 26 | always pass; all keep; ref 0x80, read mask 0x80, write mask 0: no stencil effect (360 uses it for hi-stencil) |
| stencil 0 | off |

Full MCC stencil table in appendix A. Stage states read this round: structure
albedo and single pass = z 0, cull 2, RGBA on targets 0 and 1; static lighting
= z 1, cull 2; z prepass = z 0, colour writes 0; `setup_states_for_pass`: 0, 6
→ z 0 / cull 2; 2 → z 1 / cull 2; 11 → z 0 / cull 2 / blend 0 `[read
X:0x82665360, M:0x1407CAD20]`.

## 6. Lightmap decode against data

BSP: `forge_halo_shared` (512² pair, 1 per-pixel cluster of 1911 vertices, 58
per-vertex instances). Scripts `lm_decode.py`, `lm_blockorder.py`: an
independent pure-Python BC4 / DXT5 decoder, then the shader's maths (R1 §3.3,
§3.4) with `perpixel compression scalar` = 5.529691. Every check has a control
that fails.

### 6.1 Byte order — little-endian, the flag is to be ignored

Both bitmaps have `more flags` = `xbox360 byte order` `[tag]`; the pixel data
is ordinary PC block order.

| Check `[data]` | As stored | 16-bit swapped |
| --- | --- | --- |
| mean \|Δ\| between horizontal neighbours inside 4×4 blocks: intensity alpha planes | 1.09, 1.16, 0.58 | 23.4, 23.7, 22.0 |
| same, direction bitmap first block | 1.46 | 24.1 |
| lobe-0 colour < 0 at cluster vertices | 0.0 % | 12.1 % |
| max `\|dir\|` | 1.012 | 1.732 |

Baboon's existing decoder agrees with the independent one: `blam-tag-shell
extract-bitmap` output matched on 20,000 of 20,000 random texels for both
bitmaps (direction: R = G = B = first block, A = second block; intensity:
three layers stacked vertically, RGBA within ±2).

### 6.2 Channel roles

| Check at the 1911 cluster vertices `[data]` | Shader order | Control |
| --- | --- | --- |
| direction = alpha of layers (0, 1, 2) → (x, y, z): mean `dot(dir, N)`, share > 0 | **+0.931, 100 %** | (z,y,x): +0.322, 77.7 %; (y,z,x): −0.065, 37.8 % |
| direction bitmap: first block = intensity exponent (`mask.r`), second = sun visibility (`mask.a`): median luminance, mean sun mask | **2.35, 0.89** | exchanged: 0.006, 0.09 |
| lightmap UV used as stored (u·W, v·H, row 0 first): median `\|dir\|` | **0.643** | v flipped: 0.048 (lands on empty texels) |
| lobe bandwidth `\|dir\|` | median 0.643, max 1.012 | |
| colours | none negative; luminance up to 3.9 | |

Chart continuity: 584 pairs of cluster vertices share a position and normal
but have different lightmap UVs (chart seams); median \|Δ luminance\| across a
seam is 0.041 against 0.45 for random vertex pairs.

Texel order inside a block, walking triangle edges in lightmap space (12,771
steps inside blocks, 6,735 across block borders): the sun-visibility plane
steps 7.98 inside against 8.32 across as decoded; mirroring or transposing
texels inside blocks raises the across figure to 24.7–37.2. The exponent and
colour planes keep a higher across-border step as decoded (lobe-0 luminance
0.065 inside, 0.139 across); the controls are worse on every plane. Read as
per-block compression steps, not as a decode fault `[inferred]`.

### 6.3 Direction LUT and per-vertex data

`rasterizer\direction_lut_1002`: 92 × 1, `signedr16g16b16a16`, little-endian
`[tag]`. Stored word 0 is 1.0 in every entry; **direction (x, y, z) = stored
words (3, 2, 1)**, which is the shader's `.wzyx` on an r, g, b, a load.

| Check `[data]` | Words (3,2,1) | Controls |
| --- | --- | --- |
| length over the 92 entries | 0.9999–1.0000 | (0,1,2): 1.014–1.414 |
| hemisphere | z ≥ 0 in 46 of 92: a full sphere; entry 0 is (0, 0, 1) | |
| 8,756 instance vertices (5 meshes, world normals from the instance axes): mean `dot(dir, N)`, share > 0 | **+0.732, 95.5 %** | (1,2,3): +0.233, 65.6 %; (2,3,1): +0.249, 68.4 % |

- Index (`converted lightprobe` term 0 & 0x7F): maximum 91, none ≥ 92 in this
  BSP. Closes R1 open 12 for this data; other BSPs were not scanned.
- Probe counts equal the instance mesh's raw vertex counts for all instances
  checked (0 mismatches): probe j belongs to raw vertex j.
- After tool's packing and the shader's unpacking: luminance median 1.38, max
  3.24 with the block's `vertex buffer hdr scale` (2.6–4.0); sun mask levels
  0..3 occur 5576 / 48 / 91 / 3041 times.
- All 58 instances carry `analytical light index` 0xFFBEEF00 (sky 0).

### 6.4 Not verified against data

Per-pixel instance UV buffers (`per_instance_lightmap_texcoords`): this BSP
has none. The lightmap UV slot is from §4.4, not from data.

## 7. Sky follow factor

The factor is a **model (`hlmt`) field**, enabled by a model flag `[read
X:0x830701B8 `get_object_values`; consumer X:0x82741570, M:0x140881570]`:

| Model field | Effect |
| --- | --- |
| flag `If sky attaches to camera` | sets visibility-values flag 6; without it `adjust_sky_object_position` does nothing |
| `Sky parallax percent` (real fraction, "0 = camera") | k = `(byte)(percent · 255) / 255` |

```
offset = (camera position − sky root node position) · (1 − k)
every object of the sky hierarchy: node matrices' translation += offset
```

MCC reads the same flag bit and byte from its visible-object record (+116 bit
6, +123) `[read M:0x140881570]`; the MCC writer was not located.

- A sky object is created with default placement data: world origin, identity
  axes `[read X:0x8320CAB8]`, `[inferred from `object_placement_data_new`
  defaults]`. With the flag clear it stays there: drawn as a normal
  depth-tested object at world scale.
- Kit `[tag]`: of 40 sky `.model` tags only `m45\sky_wafer` and
  `m45\sky_corvette` set the flag, both with 0.6 (the sky moves 40 % of the
  camera's offset). Every other sky is fixed.
- **Flag bits differ per tag.** `sky_wafer`'s embedded layout lists `If sky
  attaches to camera` as bit 5 (10 options); the current definition has it at
  bit 6 (13 options); `sky_morning_overcast`'s layout has `model use sky
  lighting` at bit 3 where the current one has bit 2. Model flags must be
  resolved by option name; R2 §2.3's bit numbers are the engine's, not the
  files' `[tag]`, `[inferred that the loader remaps by name]`.

## 8. Other items closed in passing

| Open item | Result |
| --- | --- |
| R1 1 accum format | §5.1 |
| R1 2 sky factor | §7 |
| R1 3 second stream slot | §4.4 |
| R1 4 per-vertex block on per-pixel clusters | §4.4: inert |
| R1 5, R2 15 cubemaps | §1 |
| R1 6 single-pass constants | §4.2 |
| R1 7 mode numbers | §5.2 |
| R1 8 unidentified call | §4.8 |
| R1 9 fog game-state flags | §4.7 |
| R1 10 `force auto-exposure` | §4.6 |
| R1 11, 12 lightmap byte order, LUT | §6 |
| R1 13 360-only bodies | §4 (except open item 2) |
| R1 14 dumplings | §4.7 |
| R2 4 airprobe string id | MCC compares `light airprobe name` with string id **384**, which the MCC constant table names **`all`** (the 360 uses 383) `[read M:0x140D5B160]`, `[faux tag_files/string_id_constant_table.cpp:400]`: an airprobe name of `all` means "blend the nearest airprobes" |
| R2 5 object two-pass / single-pass | §4.2 |
| R2 16 flares on bake-only lights | §3 |
| R2 17 BSP attachment | §2 |

## 9. Still open

1. **Depth clear value** in MCC with reversed z, and whether anything changes
   the floating-point-z flag (static 1; writers not checked).
2. **Shadow-generate, dynamic-light and z-prepass structure iterators** in MCC
   (`sub_14080BF10` and the cached handlers) were not re-read.
3. **Water**: the patch vertex buffer's barycentric layout (initialiser will
   not decompile), the render-method test that skips a part
   (`sub_1407F4940`), the per-part visibility test, the underwater pass and
   the ripple / interaction textures.
4. **Per-pixel instance lightmap UVs** unverified against data (§6.4).
5. **LUT index range** checked on one BSP only.
6. **`collision_bsp_test_sphere`**: what its two flags mean and exactly when it
   reports a leaf (§2.2).
7. **Per-instance single-pass distance table**: who calls
   `set_single_pass_render_distance` (`sub_140506070`, `sub_140506BC0`).
8. **Atmosphere block accumulators**: per-field weights not separable in the
   MCC decompile (§4.7); 360 reading stands.
9. **Flag remap by name** at tag load is inferred from the kit tags, not read
   (§7).
10. **Shipping DLL**: only `render_surface_LDR_mode` was checked in
    `haloreach.dll`; everything else marked M is `reach_tag_test.exe`.
    `tool.exe` was not opened.
11. **Lens flares**: `lens_flares_create`, occlusion and fade were not read.
12. Unchanged from R2: resource field tables (1), designer zones (2), scenery
    `Lightmapping policy` (3), shadows (6), decal projection (7), model LOD
    (8), map variants (9), megalo visibility (10), device pose (11), weather
    binding (12), `sub_1407FCA80` (13), flock steady state (14).

## Appendix A — MCC stencil modes

`g_stencil_mode_settings` `[read M:0x142030680, 20-byte entries]`; both faces
use the same ops. Modes 9 and 26 equal the 360 table `[read X:0x851B6220]`;
others differ in places (e.g. 2, 3, 23) and were not compared one by one.

| Mode | Func | Pass | Fail | Z fail | Ref | Read mask | Write mask |
| --- | --- | --- | --- | --- | --- | --- | --- |
| 0 | off | | | | | | |
| 1 | always | replace | keep | keep | 0xFF | 0x00 | 0xFF |
| 2 | always | zero | zero | replace | 0x80 | 0x00 | 0x80 |
| 3 | equal | keep | keep | zero | 0x80 | 0x80 | 0x80 |
| 4 | equal | keep | keep | keep | 0x80 | 0x80 | 0x00 |
| 5 | always | keep | keep | keep | 0x80 | 0x80 | 0x00 |
| 6 | equal | zero | keep | keep | 0x80 | 0x80 | 0x80 |
| 7 | always | replace | replace | replace | 0x80 | 0x00 | 0xFF |
| 8 | always | keep | keep | keep | 0x00 | 0x00 | 0xFF |
| 9 | always | replace | keep | keep | 0xA0 | 0x00 | 0xA0 |
| 10 | notequal | keep | keep | keep | 0x20 | 0x20 | 0x00 |
| 11 | always | replace | keep | keep | 0x80 | 0x00 | 0xFF |
| 12 | equal | replace | keep | keep | 0x80 | 0xFF | 0x00 |
| 13 | equal | zero | keep | keep | 0x80 | 0x80 | 0x80 |
| 14 | always | replace | replace | replace | 0xFF | 0x00 | 0xFF |
| 15 | equal | keep | keep | keep | 0xFF | 0xFF | 0x00 |
| 16 | greater | replace | keep | keep | 0x00 | 0x07 | 0xF8 |
| 17 | always | replace | replace | replace | 0xFF | 0x00 | 0xFF |
| 18 | notequal | keep | keep | keep | 0xFF | 0xFF | 0x00 |
| 19 | always | replace | keep | keep | 0x00 | 0xFF | 0x00 |
| 20 | lequal | replace | keep | keep | 0xFF | 0x07 | 0xF8 |
| 21 | always | replace | keep | keep | 0x80 | 0xFF | 0xFF |
| 22 | equal | keep | keep | keep | 0x80 | 0xFF | 0x00 |
| 23 | notequal | keep | keep | keep | 0x40 | 0xFF | 0xFF |
| 24 | always | replace | replace | keep | 0x40 | 0xFF | 0xFF |
| 25 | notequal | keep | keep | keep | 0x40 | 0x40 | 0x40 |
| 26 | always | keep | keep | keep | 0x80 | 0x80 | 0x00 |
| 27 | always | replace | keep | keep | 0x00 | 0x00 | 0x77 |
| 28 | always | replace | keep | keep | 0x00 | 0x00 | 0x80 |
| 29 | always | replace | keep | keep | 0x10 | 0x00 | 0x10 |
| 30 | equal | zero | keep | keep | 0x10 | 0x10 | 0x10 |
| 31 | notequal | keep | keep | keep | 0x80 | 0x80 | 0x00 |
| 32 | always | replace | keep | keep | 0x80 | 0x00 | 0xF7 |
| 33 | less | zero | keep | keep | 0x10 | 0xFF | 0xF7 |

Packing, for reading other tables: blend dword = source (bits 0–4), dest
(5–9), op (10–12), alpha source (13–17), alpha dest (18–22), alpha op
(23–25), write mask (26–29), D3D11 enum values; depth-stencil qword bit 0
depth enable, bit 1 depth write, bits 2–5 compare; stencil ops dword = fail
(bits 0–3), z fail (4–7), pass (8–11), func (16–19).

## Appendix B — names set in `reach_tag_test.exe.i64` this round

`fast_checksum_3` 0x1401B5750;
`object_placement_attach_resources_to_bsp_zone` 0x140D31160,
`scenario_placement_update_bsp_attachment` 0x140D35650,
`scenario_object_update_can_place_flags_no_parent` 0x140D34EF0,
`…_with_parent` 0x140D34FC0, `calculate_object_creation_bsp_attachment`
0x140D30760, `object_placement_find_initial_location` 0x140D32630,
`c_scenario_zone_tags_registry__register_bsp_zone_resources_from_game`
0x1400E0140; `structure_lighting_info_postprocess` 0x1402A6B20,
`lights_add_max_light_in_lighting_info` 0x140D620E0,
`sample_object_lighting_from_probes` 0x140D5B160;
`s_visible_structure_part_iterator_albedo__iterate_all_parts` 0x140809630,
`…_single_pass__…` 0x140809DC0, `…_two_pass__…` 0x140809250,
`s_render_structure__handle_visible_structure_instance` 0x14080CE60,
`s_render_structure_two_pass__handle_structure_instance_part` 0x140807BC0,
`…__handle_structure_part` 0x140807DC0, `render_mesh_part_default`
0x14084BA50, `object_part_renders_in_pass` 0x1408819C0;
`get_single_pass_render_distance` 0x14040A3A0,
`set_single_pass_render_distance` 0x14040AE80,
`c_performance_throttles__update_single_pass_rendering_only` 0x140800610;
`c_dynamic_cubemap_sample__update` 0x14081F390,
`c_rasterizer__set_vertex_shader_buffer` 0x1408480C0;
`c_rasterizer_states__set_alpha_blend_mode` 0x1407C9BD0,
`…__set_z_buffer_mode` 0x1407CA8E0, `…__set_cull_mode` 0x1407CA1D0,
`…__set_color_write_enable` 0x1407CA1A0, `…__set_stencil_mode` 0x1407CA560,
`…__set_stencil_mode_with_value` 0x1407CA670, `…__set_fill_mode` 0x1407CA2B0;
`s_real_exposure_parameter__calculate_new_value` 0x1407E74D0,
`c_camera_fx_values__update` 0x1407E89C0, `choose_valid_parameter`
0x1407E7A40, `c_screen_postprocess__downsample_generate` 0x1408407D0,
`…__postprocess_bloom_buffer` 0x140841B00; `s_atmosphere_parameters__accumulate`
0x14089BAE0, `…__normalize` 0x14089BFE0,
`…__precalculate_runtime_constants` 0x14089C140,
`s_atmosphere_definition__postprocess` 0x1407FEB40,
`scenario_dumpling_test_point` 0x140355B40.

Descriptive names, the engine's own not known:
`render_geometry_postprocess_part_flags` 0x1401299D0,
`structure_cluster_get_first_cubemap_bitmap_index` 0x14081F2C0,
`structure_bsp_update_instance_imposter_distances` 0x14022D7E0,
`c_water_renderer__render_parts_for_pass` 0x14080FF60,
`c_water_renderer__render_water_part` 0x140811200,
`occlusion_queries_collect_results_for_type_mask` 0x1408693A0,
`c_surface_group__get_current_specialization` 0x140849EB0,
`atmosphere_fog_get_actual_thickness` 0x1407FF2D0.

MCC console variables identified (table at 0x142014B00…): `render_structure`
0x141F0FC64, `render_per_vertex_lit_environment` …65,
`render_per_pixel_lit_enviroment` …66, `render_single_probe_lit_environment`
…67, `render_cluster_enabled` …68, `render_use_single_pass_rendering`
0x1420579E9, `render_debug_min_single_pass_rendering_distance` 0x14205012C,
`render_debug_enable_z_prepass` 0x142050124, `render_water_refraction`
0x1420501AA, `render_water_wireframe` 0x144D622A0, `render_rain` 0x142056C74,
`render_debug_mode` 0x144D62114, `render_surface_LDR_mode` 0x142056C24,
`render_surface_HDR_mode` 0x142056C28,
`render_debug_toggle_default_lightmaps_texaccum` 0x144DDF91C.

Scratch (not in any repo):
`/private/tmp/claude-501/s/040677744439/scratchpad/r3-reach/` — `cubesum.py`,
`lm_decode.py`, `lm_blockorder.py`, `layout.py`, and `dec/` (decompiles).
