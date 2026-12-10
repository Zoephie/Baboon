# 5 — Halo: Reach (MCC): visibility, what Sapien shows, features brought back

Round 4. Builds on `4-reach-digest.md` and the reports it folds (`1-reach`,
`2-reach`, `3-reach`); nothing there is repeated except to link it.

Marks: `[read X:addr]` Xbox 360 tag-debug build, `[read M:addr]` MCC
`reach_tag_test.exe`, `[read T]` MCC tool (not opened this round), `[faux]`
`reach-tool_faux`, `[tag]` kit tags (read with `blam-tag-shell`), `[hlsl]`
kit `hlsl_include` tags, `[inferred]`. Offsets are given in **MCC/file layout**
unless marked "360". The 360 build's tag structs are 4 bytes shorter after the
sbsp's `pad64_01` (cluster portals at 360 +284, file/MCC +288). Every function
renamed in `reach_tag_test.exe.i64` is listed in Appendix B.

Source files the 360 build names: `omaha\visibility\visibility_collection.cpp`,
`visibility_portal_traversal.cpp`, `visibility_projections_and_volumes.cpp`,
`visibility_collection_structure.cpp`, `visibility_collection_objects.cpp`,
`visibility_portal_activation.cpp`, `omaha\render\render_visibility.cpp`. The MCC
binary carries the same paths under `c:\mcc\qfe1\reach\...`.

## Short answers

| Question | Answer | Ref |
| --- | --- | --- |
| How is the visible set built? | **Portal traversal per frame**, not the PVS. Camera cluster → breadth-first walk over cluster portals; each portal is projected to 2D and clipped against the hull of the portal it was seen through. Each visible cluster gets one or more 6-plane frusta ("volumes") cut down to its portal openings | A3 |
| Is the PVS used for drawing? | Only in debug (`debug_pvs`, `render_debug_full_bsp`, `debug_pvs_render_all`). The game uses it for activation, pvs-bound objects, decals, atmosphere | A1, A3 |
| What data does it need? | sbsp `cluster portals` (plane index, back/front cluster, flags, vertices), `clusters[].portals`, `leaves` + the collision BSP (for camera → leaf), `seam identifiers` (for links between BSPs), collision-BSP `planes`. **All present in loose tags** | A1 |
| Camera outside every cluster? | Starts from the last valid cluster (same BSP if still active, else the first active BSP; cluster index clamped to the BSP's count) | A2 |
| Limits | 256 working portals, 256-entry queue, 512 transformed portals, 5120 2D hull points, 128 points a portal; **75 clusters** and **256 volumes** per region; no depth limit | A3 |
| Closed doors | Door portals (`door` flag) start active and are switched off when a door machine's sphere covers them while its position is 0; the walk skips inactive portals | A3.5 |
| Instances | Per visible cluster: Havok MOPP query of the cluster's instance groups against each of that cluster's volumes (**4 planes**: the side planes, no near or far), then per group (imposter or instances), then per instance: distance fade, occlusion-query result, once per frame | A4 |
| Objects | Kept in a cluster hierarchy; an object's clusters = portal flood from its centre-of-mass cluster through portals its bounding sphere touches. Drawn if its sphere passes any volume of a visible cluster it lives in | A4 |
| Several BSPs | Clusters joined by seams collapse to one "root" cluster; the walk runs across all active BSPs with no special case | A5 |
| MCC against 360 | Same rules and constants in every function compared. MCC's `game_in_editor` is the constant `false` | A7 |
| What does Sapien open? | Not settled from these binaries: MCC's tag build compiles every editor branch out. The shared engine code (360) opens the named zone set, else **zone set 0**, and in editor mode uses **all designer zones** | B1 |
| Editor placements | In editor mode: `pvs bound` objects are created like any other; campaign rules accept every placement; multiplayer placements are not filtered without a game variant; scripts do not run (`g_run_game_scripts = !editor`) | B2 |
| Editor world content | In editor mode the BSP connect skips the decorator build, the instance-imposter build and the instance-group sphere refit (cubemaps are still built) | B3 |
| One lighting path or two? | **One.** `single_pass_per_pixel` / `_per_vertex` are the `static_*` functions compiled with `SINGLE_PASS_LIGHTING`: same vertex inputs and lightmap fetch; albedo and bump are computed in the shader instead of read from the albedo/normal targets; the shadow mask is the constant (1, .5, .5, 1); the output also writes the normal | C1 |
| Per-vertex probe index | `SV_VertexID − per_vertex_lighting_offset.x`; the offset is the mesh-local index of the cluster's first per-vertex vertex (0 for instances), so `SV_VertexID` must be the **mesh-local** vertex index | C2 |
| SSAO in MCC | Runs: stage 7 (`render_fullscreen_shadow_buffer`), when the scenario `global ssao` is set and the ssao type ≠ 0; final pass explicit shader 154 | C4 |

## Part A — Visibility

### A1. Data

Counts from `m50_000`, `m50_040` and `20_sword_slayer` (main, `_shared`,
`_hidden`), with `blam-tag-shell` block counts `[tag]`.

| Data | Fields read by the engine | m50_000 | m50_040 | 20_sword_slayer (main/shared/hidden) | Who builds it |
| --- | --- | --- | --- | --- | --- |
| sbsp `cluster portals` (80 B) | `back cluster` +40, `front cluster` +42, `plane index` +44 (a plane of the BSP's **collision BSP**), `flags` +64, `vertices` +68 (point3 each). `oriented bounds`, `centroid`, `bounding radius` are used for the door search (A3.5) and `sphere_intersects_cluster_portal` | 8 | 15 | 33 / 0 / 0 | tool at structure import; present |
| portal `flags` | bit 1 `one-way`, bit 3 `no-way` (never traversed), bit 4 `one-way-reversed`, bit 2 `door` | — | — | — | import |
| sbsp `clusters[].portals` (short indices) | the cluster's portal list | 3 on cluster 0 | 1 | 2 | import |
| sbsp `clusters[].flags` | bit 1 `door portal` (cluster has a door; PVS-with-doors path) | | | | import |
| sbsp `leaves` (1 B: `cluster`) + collision BSP (`resource interface/raw_resources[0]/raw_items/collision bsp`: `bsp3d nodes`, `planes`, `leaves`) | camera/point → leaf → cluster | 15,491 leaves; collision BSP 28,887 nodes, 9,889 planes, 15,491 leaves | 11,297 | 3,308 / 882 / 293 | import |
| sbsp `seam identifiers` (`cluster mapping[]`: `cluster_index`, `cluster center`) | runtime seam globals → root clusters, connected clusters | 59 | 59 | 8 / 8 / 8 | import (seams); joined at BSP activation by `structure_seams_initialize_for_new_structure_bsp` `[read X:0x82D16690]` |
| scenario `zone set pvs[]` (44 B): `structure bsp mask`, `version` (= 11), `flags` (`empty debug pvs`), `bsp checksums[]`, `structure bsp pvs[]` (72 B: `cluster pvs`, `cluster pvs doors closed`, `attached sky indices`, `visible sky indices`, `mutiple skies visible bitvector`, `bsp cluster mapings` {root, attached, connected}), `portal=>device mapping` | PVS rows; sky; door bookkeeping | m50: 13 PVS blocks | | | tag build at zone-set activation **only if** version ≠ 11, BSP count differs, or a `bsp checksum` ≠ that sbsp's `import info checksum`; else stored data is used `[read X:0x83301A60]` |
| scenario `zone sets[].pvs index`, `runtime bsp zone flags` (+276; the engine reads this, not `bsp zone flags`) | which PVS, which BSPs | 18 zone sets | | | `scenario_postprocess_zone_sets` (runtime flags = authored ∩ existing BSPs) `[faux scenario_definitions.cpp:339]` |
| sbsp `cluster to instance group mopps` (+540), `cluster to instance group spheres` (+564, 16 B: `flags` bit 0 `optimized mopp`, `instance group indices`), `instance group to instance spheres` (+576, 40 B: `center`, `radius`, `cluster count`, `flags` +18, `maximum imposter distance` +20, `minimum centrifugal distance from group center` +24, `instance indices`), `instance group to instance mopps` (+552), `clusters[].instance imposter cluster mopp index` (+66), sbsp `flags` bit 0 `has instance groups` | instance culling | 6 / 6 / 295 / 295 groups | 14 / 15 / 180 / 180 | 19/19/155/155 (main) | import; present |
| instance `world bounding sphere center` +100, `radius` +112, `imposter transition complete distance` +116 | fade, occluder flag | 2,165 instances | 1,650 | 1,795 | `!` fields: rebuilt by `structure_bsp_update_instance_imposter_distances` (named in round 2) |
| sbsp `sky owner cluster` | not read by the visibility code (checked: no reference in the functions of A3–A4) | 32 | 32 | 32 | |

PVS content check `[tag]` (m50): the shipping zone sets carry real rows (zone
set 0 `set_panoptical_010_020` → PVS 7: cluster 0 of BSP 0 sees bits 0x19 in
its own BSP, 0x37FE in BSP 1, 0xC in BSP 2). The debug zone sets (`all`,
`bsp_*`) carry `empty debug pvs` = every bit set (built with
`g_pvs_building_disabled`; `scenario_zone_set_pvs_initialize` fills ones
`[read X:0x82FE6560]`). All 13 `bsp checksums` of PVS 8 equal the sbsps'
`import info checksum`, so nothing is rebuilt at load.

PVS builder, for completeness (`build_zone_set_pvs` → `build_pvs_row`
`[read X:0x83301F88, 0x83302288]`, MCC `0x1401129C0`): per cluster, a portal
flood over seam-connected clusters honouring one-way and door portals, twice
(doors open / doors closed), then `commute_pvs`. The renderer does not need it.

### A2. Where the camera is

`c_world_view::get_starting_cluster` `[read X:0x8268ED80, M:0x140839230]`:

1. `scenario_cluster_reference_from_point(camera position)`: for each active
   BSP in index order, `bsp3d_test_point` on that BSP's collision BSP
   (`global_collision_bsp_get`) → leaf → sbsp `leaves[leaf].cluster`; first hit
   wins `[read X:0x82D18D00, 0x82D190C0, 0x82D191D0]`.
2. Found: remember (bsp, cluster) in the view; "outside" = false.
3. Not found: "outside" = true; bsp = the remembered BSP if it is still active,
   else the first active BSP; cluster = remembered cluster clamped to
   `[0, clusters.count − 1]`. The traversal then runs from that cluster as
   usual. A fresh view's remembered values are not initialised here
   `[inferred: a fresh preview should seed BSP first-active, cluster 0]`.

`c_visibility_collection::compute` also re-derives the cluster with
`scenario_location_from_point` if the caller passes an invalid one `[read
X:0x82E83788, M:0x1403645F0]`.

### A3. The per-frame build

Entry: `c_player_view::compute_visibility` `[read X:0x82729438,
M:0x1408339B0]` → `render_visibility_camera_collection_compute` `[read
X:0x82774B90, M:0x140855EF0]` → `c_visibility_collection::compute(type 0,
flags, 1 projection, radius 1024, …)` `[read X:0x82E82CE8, M:0x1403645F0]`.

**Projection** (560 B) `render_visibility_build_projection` `[read
X:0x82766BC8]`: basis from camera forward/up, position = camera; world→view
matrix at +4, view→world at +56; near plane at +116 = (forward, dot(pos,
forward) + near) with flag +108; far bounded flag +132 = 1, far distance +136 =
camera far; screen hull +512/+516 = the projection's bounds rectangle as a
4-point polygon; the full-frustum volume at +144.

**Shape** chosen in compute:

| Condition | Shape | Builder |
| --- | --- | --- |
| type 0 and (flag 0x10 or `debug_pvs` or `render_debug_full_bsp`) | 2 PVS | `visibility_build_region_from_pvs`: every PVS-set cluster with the whole frustum as its volume `[read X:0x8304BC90, M:0x1406A2130]` |
| no projections, or radius < 3.0 and not flag 0x20 | 1 sphere | `structure_clusters_in_sphere` (A4) |
| otherwise (the camera) | 0 projections | `visibility_build_region_from_projections` `[read X:0x830493D8, M:0x1406A1C90]` |

**Portal walk** (shape 0), per projection:

1. Seed working portal: the camera cluster mapped to its **root** cluster
   (structure context +144 MCC / +96 360: per cluster, the seam root), hull =
   the projection's screen hull, bounds = projection bounds `[read
   X:0x8304A5F8]`.
2. Queue (FIFO, 256). Pop a working portal; look up the root cluster's portal
   list in the scenario portal context (built once per zone set by
   `scenario_portal_context_build`: for each root cluster, the portals of every
   seam-connected cluster, as (cluster reference, portal index) pairs; ≤ 2048
   lists, ≤ 8192 entries) `[read X:0x82F6B300, 0x82F6B710–0x82F6BDD8]`.
3. For each portal: other cluster = whichever of back/front is not this one,
   mapped to its root. Skip if that root equals the current cluster or the
   portal has `no-way` `[read X:0x83049C10, M:0x14069FCB0]`.
4. `transform_portal` (cached per (bsp, portal)) `[read X:0x8304C270]`:
   vertices → view space; clip to z ≤ −1/128 (plane (0,0,−1), ε 0.0078125);
   project (x, y)/(−z). **Facing** from the camera's signed distance to the
   portal plane (collision-BSP plane `plane index`) `[read X:0x8304C9C0]`:
   - |d| ≤ 1/64: 3 if the camera's projection onto the plane lies inside the
     portal polygon (then the hull is the **whole screen hull**) or if any point
     survived clipping (then the hull is the 2D bounds expanded by 1/256 as a
     rectangle); else 0.
   - else 0 if nothing survived, 3 if 1–2 points survived, else 2 (d ≥ 0) or 1
     (d < 0); facing 1 reverses the vertex order.
   - nearest depth = min(−z) (or `structure_distance_to_portal` when ≤ 1/128);
     facing → 0 if the projection is far-bounded and nearest depth > far.
5. Traversal test `[read X:0x8304A0B0, M:0x14069F700]` — "back" = the current
   cluster is the portal's `back cluster`:
   - facing 1: pass if not back and not `one-way`;
   - facing 2: pass if back and not `one-way-reversed`;
   - facing 3: pass if neither flag, or `one-way` and back, or
     `one-way-reversed` and not back;
   - facing 0: reject.
   Then the portal's 2D bounds must overlap the working portal's bounds; the
   same (bsp, portal) must not already be on this path's parent chain; the
   portal must be **active** (`portal_activation_portal_is_active`, A3.5).
6. New working portal: hull = `convex_hull2d_intersect(parent hull, portal
   hull)` (ε 1e−4; failure → parent hull); rejected if < 3 points. Mark the
   portal visible in the collection's portal bitvector; enqueue. Overflow flags
   (stack, queue, transform cache) only log an event.
7. Merge `[read X:0x8304A848]`: per cluster, two working portals merge when
   the area of their combined 2D bounds < 1.5 × the sum of their areas.
8. Region `[read X:0x8304AB40, 0x8304B048, 0x8304B878]`: walk working
   portals in push order (so breadth-first, camera cluster first). Each root
   cluster and every seam-connected cluster becomes a region cluster (≤ 75).
   Each unmerged working portal adds a **volume** (≤ 256) built by
   `visibility_volume_build(projection, its 2D bounds)` `[read X:0x8303E270]`:
   six planes (left, right, bottom, top through the rectangle edges; near =
   the projection's near plane; far at the far distance), its bounds box and
   corner vectors. A region cluster holds per projection {volume count, first
   volume}, its parent region cluster, and a "near" byte set when the portal's
   distance ≤ the near z plane.
9. The region's lookup table is sorted by (bsp, cluster) for binary search;
   the cluster list itself stays in discovery order `[read X:0x8304BBB8,
   0x8275D8C8]`.

**Volume test** `visibility_volume_test_sphere` = sphere against six planes:
0 outside, 1 intersecting, 2 inside `[read X:0x82766668]`. A sphere passes a
region cluster if any of its volumes returns ≠ 0 (`visibility_region_test_sphere`
`[read X:0x8303F8A0]`).

**Secondary views** `[read X: callers of 0x82E82CE8; M: callers of
0x1403645F0]`:

| View | Collection |
| --- | --- |
| Player view, texture camera | type 0 camera collection, as above |
| Lights (`c_lights_view::compute_visibility`) — rerender, screen-space and cpu lights | type 1, light projections from `light_build_visibility_projections` (≤ 6), radius = light radius: **sphere shape when radius < 3** `[read X:0x826A03E0, M:0x14082C050]` |
| Rain occlusion | type 0, flag 0x20 (never sphere), 1 projection, radius 0 `[read X:0x82772810 name; M:0x140878970]` |
| Lightmap shadows | **no collection**: casters come from the player collection (`object_has_visible_shadow`, below) `[read X:0x82735678]` |
| First person | no collection: the unit and its equipment child are added directly `[read X:0x82747248]` |

### A3.5 Doors

`portal_activation_door_portal_search_for_doors` at BSP activation `[read
X:0x832AD470]`: all portals start active (`initialize_for_new_structure_bsp`
sets every bit). For each `door` portal, every **machine** (object type 7)
in its back or front cluster whose machine tag `type` is 0 (door) or has
flag bit 3, whose bounding sphere centre lies within portal radius + sphere
radius of the portal `centroid`, and that `sphere_intersects_cluster_portal`:
the nearest owns the portal. Owned portals are recorded in the zone-set PVS
`portal=>device mapping` and set **inactive**, then active again if the
machine's current position (+448) ≠ 0. Machines then switch their portals as
they move (`portal_activation_update_machine_activity`). For a still preview:
a door portal is open iff its owning machine's initial position ≠ 0 (2-reach
§11's `initially open` gives position 1.0).

### A4. What the result gates

| Thing | Rule | Ref |
| --- | --- | --- |
| Cluster parts | Each region cluster whose `mesh index` is valid sets its bit in the visible-cluster bitvector and adds a visible-cluster record (≤ 75: cluster ref, region index, mesh index) in region order. No per-cluster frustum test beyond being reached | `[read X:0x82EE8B38, M:0x140472BE0]` |
| Instances | Only if sbsp `has instance groups` and the cluster's mopp index ≠ −1 and shape 0. Per volume of the cluster: MOPP query with the volume's **first 4 planes** (`g_visibility_frustum_plane_count` = 4 in both builds) over `cluster to instance group mopps[mopp index]`, giving fully and partially inside groups; groups seen once per frame. Group skipped if `flags` & mask (mask = `is decorator type` when a throttle bit is set). Group drawn as imposters when distance(group `center`, camera) > `maximum imposter distance` · s + `minimum centrifugal distance` (s = throttle LOD scale / FOV scale) and the sbsp has an `instance imposters` tag; else partial groups re-query `instance group to instance mopps` with the same planes, full groups take all `instance indices` | `[read X:0x82EE90D0, 0x82EE9D18, 0x82EEBB10, 0x82EEAD68; M:0x140472FB0]` |
| — per instance | Once per frame across clusters (a mark bit). alpha = `fade(d, imposter transition complete distance, 0.15, 3.0, s)` with d = camera to `world bounding sphere center` and fade = clamp((D·s − d)/(min(0.15·D·s, 3) + 1e−4)); then the GPU occlusion result (`rasterizer_instance_occlusion_modify_visibility`: occluded last frame → alpha 0). alpha > 0 → added to the cluster's visible-instance list with the fade byte; flag 0 ("occluder") when alpha ≥ 1, radius > 0.4, d < 30, radius/d > 0.05 and the query allows. alpha < 1 → also an instance imposter with the inverse fade | `[read X:0x82EEA678, 0x82EEACA0, 0x82E84368; M:0x1404726E0, 0x140364CF0]` |
| Objects | Cluster membership: object location = cluster at its centre of mass (retried 0.2 up; bounding-sphere centre if the centre of mass lies outside the sphere); cluster set = `structure_clusters_in_sphere`: the location's seam-connected clusters, then a flood through every portal `sphere_intersects_cluster_portal` accepts; objects with data flag 20 are in all clusters; sky objects use `calculate_sky_object_cluster_visibility` (`attached sky indices`). Kept in the collision hierarchy, updated on move. Per visible cluster, `collision_hierarchy_cluster_test_frustum` walks that cluster's objects; a root object is visible when its sphere × `g_visibility_bounding_sphere_scale` (1.0) passes a volume of that cluster (or flag 0x10); occluded-last-frame sets a flag | `[read X:0x82B43190, 0x832A36C0, 0x83064410, 0x83036BF0]`; inner hierarchy walk `0x830645E8` did not decompile |
| Object shadows | Single player window only: a root object also enters the list when its shadow's potential bounds sphere passes the cluster volumes and `object_shadow_visible` agrees | `[read X:0x83037798]` |
| Lights | `light_theoretically_produces_light`, priority/fade > 0, then the light's bounding sphere against the cluster's volumes (sphere shape: centre distance; PVS shape: always); ≤ 800 visible lights | `[read X:0x83037458]` |
| Decorators | Per visible cluster's decorator blocks: block sphere through `visibility_region_test_sphere` | `[read X: caller list]`; 2-reach §5.3 |
| Decals | A decal system draws when any of its ≤ 4 cluster references is visible (`g_decal_cull` on); preplaced decals by cluster likewise | `[read X:0x82DC01E8, 0x82DBD600]` |
| Effects | Particle emitters, beams, light volumes test against the **projection's whole frustum** (`visibility_volume_test_sphere` on region +160), not the portal volumes | `[read X: callers of 0x82766668]` |
| Sky | A sky object is an object whose cluster set is its `attached sky indices` clusters; visible when one is | above; 1-reach §4 |

### A5. Several BSPs

Seams make clusters of different BSPs one: `structure_seams_root_cluster_reference_get`
picks a root per seam-connected set; the walk, the region and the portal
lists work on roots and add every seam-connected cluster to the region
`[read X:0x8300CB40, 0x8300B5C0, 0x8304AB40]`. Portals never cross BSPs
themselves; seams carry the link. All active BSPs (the zone set's `runtime
bsp zone flags`) take part. m50's `all` set (13 BSPs) has `empty debug pvs`,
but that does not matter to drawing.

### A6. Culls on top

Object fade and imposters: 2-reach §10. Instance fade: A4 above (same formula
as 2-reach's `fade`). Instance-group imposters: A4. Decorator LOD: 2-reach §5.
Single-pass distance: 3-reach §4.2. GPU occlusion queries for instances,
objects, water bounding boxes: results from earlier frames hide things; a
preview may skip them (draws more, never less).

### A7. MCC against the 360 build

Compared function by function: compute and shape choice, portal walk,
traversal test, region build, structure collector, instance add, fade
formula, starting cluster, SSAO entry. **No behavioural difference found.**
Differences seen: MCC can override the collector's LOD scale with a debug
value; the 360 `compute_alpha_fade_from_distance` is MCC `0x140364CF0`
(MCC's `0x140364C00` is the `…2` variant); MCC `game_in_editor` returns 0.

### A8. What the previewer's engine must provide

| Query | Reads |
| --- | --- |
| Point → leaf → cluster per active BSP | collision BSP `bsp3d nodes`, `planes`; sbsp `leaves` |
| Seam roots and connected clusters | sbsp `seam identifiers[].cluster mapping` (or the zone-set PVS `bsp cluster mapings`, which store root/attached/connected) |
| Portal list per root cluster | sbsp `clusters[].portals`, `cluster portals` back/front |
| Portal geometry | portal `vertices`, `plane index` → collision BSP `planes`, `flags` |
| Door state | `door` portals, machine placements, machine tag `type`/flags, initial position |
| Convex 2D clip and hull intersect | — |
| Volume build and sphere test | projection, near/far |
| Instance groups | the four instance-group blocks and their MOPPs (or test group spheres and instance spheres against the 4 side planes instead of running MOPP code — same set, more tests) |
| Object clusters | sphere vs portal polygon flood |

## Part B — What Sapien shows

**What this cannot establish.** Sapien's own executable is not available. MCC's
`reach_tag_test.exe` compiles `game_in_editor()` to `return 0` `[read
M:0x14005A9C0]`, and MCC tool's stub is also `false` `[faux
editor_stubs.cpp:14]`. The rules below are the **shared engine code's editor
branches** in the 360 tag-debug build, where `game_in_editor` is a real flag
(74 callers). Sapien's launcher, camera start and UI defaults are not readable
here.

### B1. Zone set on opening

- Game start: zone set = `scenario_zone_set_index_from_string(options name)`,
  which returns **0** when no name matches; a debug BSP-mask override can
  replace it `[read X:0x82D19780, 0x82D750E0, 0x82DB7508]`.
- Order in `main_game_start`: designer zones, global objects, players, then
  `scenario_activate_initial_zone_set` `[read X:0x82D19A88, 0x82D19D90]`.
- Switching in the editor: `editor_switch_zone_set` = `scenario_switch_zone_set`
  `[read X:0x82640080, 0x82D75990]`.
- Designer zones: game start mask = 0; in editor mode
  `scenario_zone_set_compute_new_designer_zone_mask` returns **every designer
  zone** minus the forbidden ones `[read X:0x832F21A0, 0x82D19A08 disassembly]`;
  unused designer-zone resources are only detached outside the editor `[read
  X:0x82D1F138]`.
- Zone-set list: the editor keeps every authored zone set; a cache build
  removes `debug purposes only`, the internal per-BSP sets and `all`-named sets
  covering every BSP `[faux scenario_definitions.cpp:339-404; read X:0x82F364A8]`.
  m50's zone set 0 is `set_panoptical_010_020` (BSPs 0, 1, 2, 10, 12) `[tag]`.

Recommendation for "matches Sapien" `[inferred]`: open zone set 0 with all
designer zones; offer the authored list including debug sets.

### B2. Placements, editor against game

| Item | Game | Editor mode | Ref |
| --- | --- | --- | --- |
| `pvs bound` | created only by PVS activation; deleted on deactivation | created by the normal zone-set pass and as global objects; never deleted by deactivation; the pvs-bound pass is skipped | `[read X:0x82BD78D0, 0x82BD9860, 0x82BD4AE0, 0x82B3BC60]` |
| `not automatically` | skipped | skipped in the creation loops (no editor test there); `object_name_can_be_placed_automatically` is always true while the editor game runs | `[read X:0x82BDA3E8]` |
| `startup` (global) | global pass | same, pvs-bound included | `[read X:0x82BD9860]` |
| Object activation by PVS | yes | skipped (`objects_activation`) | `[read X:0x82B37FD8]` |
| Campaign engine | `requires_scenario_object` as rules say | always true; `requires_unplaced_object` true | `[read X:0x83533140, 0x835331B0]` |
| Multiplayer filters | game variant filters (symmetry, engine flags, megalo spawn flag, item types) | no variant: everything placed, except placements with spawn flag bit 3 when `game_engine_shortcuts_on_map_allowed()` is false (its no-variant value not read) | `[read X:0x82BD5B98]` |
| Designer-zone objects | only when the zone's palette tags load | all zones load `[inferred: placements of unloaded palette tags fail as null palette entries]` | B1 |
| AI | `ai_place` rules (2-reach §9) | `merge_scenario_ai_resources(editor)`; `squads_test_activation` ORs in the editor flag; AI placement itself not read | `[read X:0x82F36F48, 0x8388C840]` |
| Scripts | run | **not run** (`g_run_game_scripts = !game_in_editor()`); cinematic start fade skipped | `[read X:0x82E4B880, 0x82E0C630]` |
| Script-created objects | as scripts run | none (scripts off) | same |
| Map-variant palettes | Forge menu | not used for creation | 2-reach §1.7 |

### B3. World content

In editor mode `structure_bsp_connect_to_scenario_resources_locked` skips
`structure_bsp_build_decorators_from_scenario`,
`structure_bsp_build_instance_imposter_resources`,
`recalculate_instance_group_bounding_spheres` and the acoustic samples; it
still builds cubemaps `[read X:0x82FECAC8]`. So the editor build has **no
runtime decorator blocks and no instance-imposter geometry** from this path
(Sapien may draw decorators through its own brush code; not visible here).
Render-method references resolve "tracked" in the editor `[read
X:0x826E7F70]`; the editor viewport replaces the game's in `begin_frame`
`[read X:0x826638A0]`. No editor default for exposure, fog or lighting was
found in these branches.

### B4. Editor-only overlays (list)

Editor flags (`editor_flag_new_internal`), comments, trigger volumes, kill
volumes, spawn and squad markers, cluster/portal debug views
(`render_debug_structure_cluster_visibility`, `render_region_cluster_portals`,
`visibility_debug_portals_2d`), decorator brush, flying camera.

## Part C — Features brought back

### C1. One lighting path

`[hlsl templated/entry_points, hlsl_entry_points, templated/templated_globals,
hlsl_constant_persist, shadows/shadow_mask]`:

- `single_pass_per_pixel_vs/ps` is `#define`d to `static_per_pixel_vs/ps`;
  `single_pass_per_vertex` likewise to `static_per_vertex`. Both define
  `SINGLE_PASS_LIGHTING_ENTRY_POINT` and `SINGLE_PASS_LIGHTING`.
- Same vertex inputs (lightmap UV stream for per-pixel; `SV_VertexID` and the
  probe buffer for per-vertex), same `sample_lightprobe_texture` /
  `decompress_per_vertex_lighting_data`, same analytical light.
- `SINGLE_PASS_LIGHTING` changes: (1) `get_albedo_and_normal` computes
  `calc_bumpmap_ps` + `calc_albedo_ps` (+ analytical mask when opaque) instead
  of loading `albedo_texture` s10 / `normal_texture` s11 (which are not
  declared); (2) `get_shadow_mask` returns (1, .5, .5, 1); (3) the output is
  `accum_pixel_and_normal` via `convert_to_render_target(color, bump_normal,
  …)`.
- Transparent (`BLEND_MODE_OFF` undefined) lighting entries already compile
  with `SINGLE_PASS_LIGHTING`.

So one generated shader body serves both; the single-pass variant is the
transparent-style one with the normal output and no screen shadow mask.

### C2. Per-vertex probe fetch

`int i = vertex_index − per_vertex_lighting_offset.x; fetch_stream(i, …)`
`[hlsl entry_points:934; also glass, foliage, terrain, water]`. The tool
writes `pervertex block offset` = the mesh-local index of the cluster mesh's
first per-vertex-part vertex (per-vertex vertices are the tail of the mesh's
raw vertices; asserted equal to the minimum index of the per-vertex parts)
`[faux faux_helper_commands.cpp:1477]`; instances use 0 (3-reach §4.4). So
`vertex_index` must be the **mesh-local** vertex index. D3D11 `SV_VertexID`,
WGSL `@builtin(vertex_index)`, Metal `[[vertex_id]]` and Vulkan
`gl_VertexIndex` all include the draw's base vertex: a wgpu port either draws
each mesh from its own buffers with base vertex 0, or adds its base vertex to
the offset uniform. MCC's own `DrawIndexed` base-vertex argument was not
located this round `[inferred 0 from per-mesh buffers]`.

### C3. Imposters

- Instance imposters: data = sbsp `instance imposters` (`iimz`) +
  `instance group` imposter distances + instance `imposter transition complete
  distance`, `imposter policy`. Chosen per group (A4 distance rule) or per
  instance as the cross-fade partner when alpha < 1. Draw: explicit 117, vertex
  type 26 (1-reach §2.8, 2-reach §10). The geometry is built at BSP connect
  (`structure_bsp_build_instance_imposter_resources`), skipped in the editor
  (B3).
- Object imposters: 2-reach §10 (model `imposter model`, policy, `imposter
  render distance`).

### C4. SSAO

`render_ssao` `[read M:0x1407FD180]` from `c_player_view::render_fullscreen_shadow_buffer`
`[read M:0x1408365F0]`, before rain occlusion: runs when scenario `global
ssao` ≠ NONE, the render-ssao global is on, a per-thread flag 0x10 is set and
throttle flag 0x20 is clear. ssao type (def byte 1) 0 = off; a screenshot
override forces type 5. Types 1, 2, 4, 5 downsample depth (explicit 98, then
39) 1–3 steps (by height / 720); types 2 and 5 build a mask with explicit 98
entries 1 and 5 into targets 76/77 and a stencil 32 stamp; final pass explicit
154 entry `table[type]` (26 when the 4318 setting holds), blend 17, stencil 33.
Constants: 0x680002 = 6 vectors from def +64; 0x6C0000 = (1/near-or-far,
depth scale, def +48, def +56); 0x680000 = inverse target size and kernel
4.5 × two globals. Kit: m50 `globals\defaults\default`, 20_sword_slayer
`globals\defaults\default_heavy` `[tag]`.

### C5. Rerender lights

Each `rerender lights` light runs its own type-1 visibility collection
(A3 table) and redraws what it reaches with `dynamic_light` /
`dynamic_light_hq_shadows` in stage 10. The draw loop
(`c_lights_view__render` `M:0x14082CBF0`) and its shadow map were not read
this round.

### C6. Bodies still read only in the 360 build

Not re-read this round: decal `collide` and `build_mesh`, the lightmap ray
sampler, light dispatch, shadows, object fades, model LOD. Still open as in
the digest §8.

### C7. Flocks and rain

Not reached. Known: rain occlusion has its own collection (A3) and draws in
`render_fullscreen_shadow_buffer` after SSAO `[read M:0x1408365F0]`.

### C8. Forge and megalo

Read this round: `object_placement_allowed_by_game_engine` `[read
X:0x82BD5B98]` — with a game variant, a placement with multiplayer properties
needs: symmetry match (+32: 1 symmetric-only, 2 asymmetric-only) unless
sandbox; its engine-type flags (+36) to include the current engine; spawn
flag bit 2 → the engine's own test (vtable +172; megalo label visibility);
spawn flag bit 3 → shortcuts allowed; item types grenade (2), equipment (5),
powerup (4), turret (10) gated by the variant. The `.mvar` format and where
MCC reads it were not reached.

## What stays open

| Item | What would settle it |
| --- | --- |
| Sapien's opening zone set, camera, render defaults | Sapien's executable or its IDA database |
| Inner object-hierarchy frustum walk (`0x830645E8`, no decompile) | read its disassembly or the MCC twin |
| MCC `DrawIndexed` base vertex for structure | locate the structure draw call in MCC (context vtable +0x60) |
| `game_engine_shortcuts_on_map_allowed()` with no variant | read it |
| Rerender-light draw loop and shadow map; C6 bodies; flocks; rain; `.mvar` | next round |
| Fresh-view seed when the camera starts outside every cluster | read the `c_world_view` constructor |

## Appendix A — layouts (MCC)

| Struct | Fields |
| --- | --- |
| visibility projection (560) | +0 byte; +4 world→view 4×3; +56 view→world (scale, basis, position +96); +108 near flag; +112 near; +116 near plane; +132 far bounded; +136 far; +144 volume; +512 hull count; +516 hull points (2D) |
| visibility volume (368) | +0 six SIMD planes; +96 projection index; +98 region cluster; +100 portal plane index; +104 portal bsp; +108 2D bounds; +124 nearest depth; +128 four corners; +176 origin; +188 3D bounds; +212 six planes (left, right, bottom, top, near, far); +308 four edge vectors |
| region cluster (30) | +0 near byte; +2 parent region cluster; +4 cluster reference (bsp, cluster); +6 volume counts[6]; +18 first volume[6] |
| region | +0 projection count; +16 projections; +3376 cluster count; +3378 clusters[75]; +5628 sorted lookup[75]; +5928 volume count; +5936 volumes[256] |
| collection input | +100144 cluster; +100156 flags (0x4 no structure, 0x8 no objects, 0x10 PVS/all, 0x20 never sphere, 0x40 no traversal); +100164 position; +100176 radius; +100180 type; +100184 shape; +100188 visible-cluster bits [16][8]; +100700 visible-portal bits [16][1024]; +102748 region index per cluster [16][255] |

## Appendix B — functions named in `reach_tag_test.exe.i64`

`game_in_editor` 0x14005A9C0, `scenario_location_from_point` 0x14008BE90,
`build_zone_set_pvs` 0x1401129C0, `scenario_build_zone_set_pvs` 0x140113A20,
`structure_bsp_compute_cluster_active_pvs` 0x1401282E0,
`portal_activation_portal_is_active` 0x140157760,
`c_visibility_collection__compute_alpha_fade_from_distance2` 0x140364C00,
`c_visibility_collection__compute_alpha_fade_from_distance` 0x140364CF0,
`c_visibility_collection__compute` 0x1403645F0,
`c_visibility_collection__collect_objects_and_lights_from_regions` 0x140470F10,
`s_visibility_structure_collector__add_single_structure_instance` 0x1404726E0,
`s_visibility_structure_collector__collect` 0x140472BE0,
`s_visibility_structure_collector__collect_cluster_instanced_geometry_from_projections` 0x140472FB0,
`c_visibility_collection__collect_structure_elements_from_regions` 0x140473D20,
`build_working_portal_stack_add_working_portal_to_region` 0x14069E8A0,
`build_working_portal_stack_build_region` 0x14069EDA0,
`build_working_portal_stack_traverse_portal` 0x14069F700,
`build_working_portal_stack_traverse_portals` 0x14069FCB0,
`visibility_build_region_from_projections` 0x1406A1C90,
`visibility_build_region_from_pvs` 0x1406A2130, `render_ssao` 0x1407FD180,
`c_lights_view__compute_visibility` 0x14082C050,
`c_player_view__compute_visibility` 0x1408339B0,
`c_world_view__get_starting_cluster` 0x140839230,
`render_visibility_camera_collection_compute` 0x140855EF0,
`c_rain_occlusion_view__compute_visibility` 0x140878970.
