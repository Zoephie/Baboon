# 5 — Halo 2 (MCC): visibility, what Sapien shows, open items

Round 4 for the scenario previewer. It builds on `4-h2-digest.md` and the reports it cites (**1-h2**, **2-h2**, **3-h2**), and does not repeat them.

## 0. Sources, method, marks

| Mark | Meaning |
|---|---|
| `[read M:addr]` | MCC game `halo2_tag_test.exe.i64`, decompiled (Hex-Rays) or disassembled |
| `[read S:addr]` | MCC Sapien `halo2_mcc/sapien.exe.i64` |
| `[read X:addr]` | 2003 `halo2tagdebug.xbe.i64` (Bungie symbols), used for names |
| `[tag]` | Kit tags under `~/Halo/halo2_mcc/tags`, read with `blam-tag-shell -g halo2_mcc` (`get`, `find`, `deps`, `repl`) |
| `[inferred]` | Follows from what was read; the deciding code was not read |

- **MCC wins.** Where 2003 differs it is listed in §A6.
- The 2003 Sapien and MCC `tool` databases were not opened: MCC Sapien answered Part B directly.
- **Functions renamed**, both databases saved. **M**: `render_visibility_compute_camera` 0x6A9CD0, `visibility_collection_build` 0x57A680, `visibility_collection_setup` 0x57CBF0, `visibility_build_region_from_projections` 0x679DB0, `…_from_pvs` 0x67A1D0, `visibility_collection_build_region_from_sphere` 0x57D120, `build_working_portal_stack_*` 0x677970 / 0x677B70 / 0x677640 / 0x6773D0 / 0x677060, `transformed_portal_cache_transform_portal` 0x6797D0, `visibility_volume_build` 0x67B540, `visibility_collection_collect_clusters_and_instances` 0x579E10, `…_collect_objects_and_lights` 0x579930, `visibility_collection_test_sphere` 0x57D4D0, `visibility_collection_add_object` 0x57C920, `structure_bsp_get_cluster_pvs` 0x4C3980, `…_closed_door_pvs` 0x4C3860, `…_pvs_with_doors` 0x4C3260, `visibility_portal_is_active` 0x57E620, `visibility_portal_set_active` 0x57E710, `visibility_portal_activation_initialize_for_new_structure_bsp` 0x57E5B0, `visibility_portal_build_door_machine_mapping` 0x57DCB0, `structure_clusters_in_sphere` 0x529710, `cluster_partition_reconnect` 0xAC6FE0, `machine_update` 0x9051E0, `render_visibility_build_projection` 0x6B3AE0, `object_lights_cast_ray` 0x52AF60, `structure_hit_find_render_triangle` 0x52A910, `object_hit_find_render_triangle` 0x52A180, `section_triangle_interpolate_lightmap_texcoord` 0x8FCB80, `scenario_resource_copy_fields` 0x4BD9C0, `scenario_resource_field_build_index_remap` 0x4BDE30, and others. **S**: `render_player_window` 0x801A80, `render_view` 0x803110, `render_visibility_compute_camera` 0x80C8A0, `visibility_collection_setup` 0x6749C0, `main_game_start` 0x48CEA1, `scenario_load_initial_structure_bsp` 0x5BEBD0, `game_options_new` 0x5E89F0, `scenario_object_belongs_on_current_bsp` 0x9DCD10, `scenario_object_created_at_map_load` 0x9DD010, `object_placement_create_bsp_objects` 0x9DAAB0, `editor_scenario_object_refresh` 0x9DBA70, `ide_frame_switch_bsp_command` 0x463D19, `editor_is_interactive` 0x44A8C1.
- Kit levels counted: `07a_highcharity` (all 9 sbsp), `multi/ascension`, `multi/zanzibar`. Flag sweeps cover all 96 kit sbsp and their lightmap tags.

---

## Short answers

| Question | Answer |
|---|---|
| How does MCC decide what is visible? | **Portal traversal** from the camera's cluster, clipped against screen-space portal polygons. The stored PVS is **not** used for the camera; it is used only by a debug toggle that is off. §A3 |
| Where does the camera's cluster come from? | Point → leaf in `sbsp.collision bsp[0]` (bsp3d tree), then leaf → cluster through `sbsp.leaves[leaf].cluster`. §A2 |
| Camera in no cluster? | The window keeps the **last valid cluster and leaf** and traverses from there; the sky is suppressed. It starts at −1, which gives an empty region: no structure, no objects, no sky. **Sapien runs the same code** (same render path, same initial −1). §A2 |
| Depth / count limits | No depth limit. A 1,024-entry working-portal stack and queue; 20,480 polygon points; 64 points per clipped polygon; 512 portals and clusters; **128 clusters per region**; 512 volumes. §A3 |
| Closed doors | A portal with flag `door` is closed while its door machine's position is 0. Mapping is nearest `machine` of type `door` whose sphere touches the portal, built at BSP activation. `no-way` portals are always closed. §A3.5 |
| Secondary views | Dynamic lights (collection 1) and shadow casters (collection 2) run their own collection. Lights are intersected with the camera's set. Water reflection does not traverse (sky only). The fog queue has its own rule, a 10 wu portal walk. §A3.6, §A4 |
| Objects | Cluster membership = `structure_clusters_in_sphere(location cluster, bounding sphere)`, at most 256 clusters per object in MCC. An object is visible if its sphere passes the region volumes of a visible cluster it is in. §A4 |
| Decorators | **Ignore portals**: a 40 wu box clipped to the frustum's world box, then a frustum test. §A4 |
| Which BSP does Sapien open? | **Index 0**: the game options are zero-filled and `initial bsp` is +688. The user switches with a "switch bsp" command (`ide_frame.cpp`). One BSP at a time, the same engine path as the game. §B1 |
| Sapien placements | Same rule as the game's BSP test (`not automatically` clear, and BSP policy or "created at map load"). An editor option, off by default, also shows `not automatically` placements. §B2 |
| Sapien scripts | **Off by default** in interactive Sapien: `run_game_scripts` = !editor; a menu command toggles it. §B2 |
| Lists or strips (open #1) | **Lists, always.** Structure and instance sections never carry render flag `0x200`, and every kit part carries `override triangle list` (38,491 sbsp parts, 41,832 lightmap parts). §C1 |
| Resource merge (open #3) | 16-type table read in full, with field types, scenario and resource offsets, and the index remap (object names, editor folders, BSP references, environment objects). §C2 |
| Object light sample (open #2) | Ray hit → collision leaf → `surface references` (strip index, **lightmap triangle index = strip index ÷ 3** in the kit) → barycentrics. Lightmap UV and base-map UV are interpolated on that triangle. Object hits use the hit object's render model. §C3 |

---

## Part A — Visibility

### A1. Data the visibility system reads

`sbsp` offsets are from `definitions/halo2_mcc/scenario_structure_bsp.json`, confirmed by the reads cited.

| Block / field | Layout | Reader | Loose kit tags |
|---|---|---|---|
| `collision bsp[0]` (+28, 96 B): `bsp3d nodes` +0, `planes` +12 (16 B plane), `leaves` +24, `surfaces` +60 … | collision BSP | leaf lookup `M 0x4BFE90` from `render_structure_find_camera M 0x69FC10`; portal planes `M 0x6797D0` (portal `plane index` → `collision bsp[0].planes`) | Populated. 07a `high_2`: 43,475 nodes, 22,871 leaves, 16,931 planes; ascension: 10,724 / 6,596 / 3,992 `[tag]` |
| `leaves` (+60, 8 B): `cluster` +0, `surface reference count` +2, `first surface reference index` +4 | render leaf ↔ collision leaf, same count | `M 0x69FC10` (cluster), `M 0x52A910` (surface references) | Populated; count equals collision leaves on every level counted `[tag]` |
| `surface references` (+96, 8 B): `strip index` +0, `lightmap triangle index` +2, `bsp node index` +4 | | object light sample §C3 | Populated (ascension 19,365) |
| `cluster data` (+108, data): the **PVS**, named `cluster_pvs_data` in the source. Per cluster ⌈n/32⌉ longs. When the data is twice that size, a second "closed-door" PVS follows | bit vectors | `M 0x4C3980`, `0x4C3860`, `0x4C3260` | Present, **exactly twice the regular size** on all 11 BSPs counted (e.g. 07a `high_2`: 3,904 B = 2 × 122 × 4 × 4) `[tag]` |
| `cluster portals` (+128, 40 B): `back cluster` +0, `front cluster` +2, `plane index` +4, `centroid` +8, `bounding radius` +20, `flags` +24 (`ai can't hear`, `one-way` 0x2, `door` 0x4, `no-way` 0x8, `one-way-reversed` 0x10, `no one can hear` 0x20), `vertices` +28 (12 B points) | | traversal `M 0x677B70`, `0x6797D0`; activation `M 0x57E5B0` | Populated: 07a 63–175 per BSP, 3–28 vertices; ascension 19, zanzibar 125 `[tag]`. Flags across all 96 sbsp: `door` on 43 BSPs (e.g. 07a `high_2`: 31), `one-way` / `one-way-reversed` in 01a, 01b, 04, 05, 07b, `no-way` in 03a, 03b, 07b, 08b `[tag: find]` |
| `clusters[i]` (216 B): `portals` +156 (short portal indices), `instanced geometry indices` +172, `bounds` +96..+116, `scenario sky index` +120, `scenario visible sky index` +122, `scenario atmospheric fog index` +123, `planar fog designator` +124, `visible fog plane index` +125, `weather` +130, `flags` +140 (`one way portal` 0x1, `door portal` 0x2, `postprocessed geometry` 0x4, `is the sky` 0x8) | | `M 0x677B70`, `0x579E10`, `0x4C3260` | Populated. `door portal` set on most clusters of door BSPs (07a `high_2`: 117 of 122); `is the sky` never set in the kit `[tag: find]` |
| `sky owner cluster` (+236, short ×32, indexed by sky) | | `M 0x579930`: objects in the owning cluster of the drawn sky are added to the camera set | 32 entries, **all −1** on every level counted `[tag]` |
| `portal=>device mapping` (+744): `device portal associations` (12 B: device id, first / count game portal), `game portal to portal map` (short) | **runtime**: cleared and rebuilt at BSP activation | `M 0x57DCB0` | Empty in loose tags (built at load) `[tag]` |
| `fog planes` (+140), cluster fog fields | | 3-h2 §2.1 | Populated |
| `weather palette` (+176), cluster `weather` | | `render_weather M 0x6ABA80` | 0 on all levels counted |
| `instanced geometry instances` (+464, 88 B): sphere centre +60, radius +72, definition +52, `lightmapping policy` +86; definitions (+452, 260 B): `render leaves` +236, `surface references` +248 | | `M 0x579E10`, `0x52A910` | Populated |
| `scenario.decorators[0]` cells | octree, no cluster link | `M 0x6D07E0` | Ready (2-h2 §4) |

There is no separate stored portal visibility (no "cluster portal PVS"): the only stored set is `cluster data`. It is written by the BSP import. The traversal needs no precomputed data beyond portals, planes and the collision BSP for the leaf lookup.

### A2. Where the camera is

`render_player_window M 0x69EAD0` → `render_structure_find_camera M 0x69FC10` `[read]`:

1. `leaf = collision_bsp_leaf_from_point(sbsp.collision bsp[0], root 0, camera position)` (`M 0x4BFE90`). It walks **the active BSP only**: there is one `global_structure_bsp`.
2. If `leaf ≠ −1`: `cluster = sbsp.leaves[leaf].cluster`. Both are stored per player window (`M 0x11EDA3C`, `0x11EDA4C`). The function returns true.
3. If `leaf = −1` (outside solid space, or no leaf): the previous window values are **kept** if both are in range, otherwise both become −1. The function returns false. `render_player_window` passes "camera outside" = true to `render_view`, which stores it in the low byte of `M 0x11EDC68`.
4. Effects of "outside" `[read]`: `render_sky_prepare_for_window M 0x6BCBF0` and `render_sky M 0x6BC5E0` skip the sky when it is set. The only other reader is a debug draw (`M 0x6C98E0`). Traversal, fog and everything else use the kept cluster.
5. The per-window values are set to −1 at render initialisation (`S 0x8017E0`: `movups xmmword_13C23A4, {−1,−1,−1,−1}`). A window whose camera has never been inside therefore has cluster −1. Then `visibility_build_region_from_projections` builds an empty region (`if cluster == NONE` it skips everything, `M 0x679DB0`): **no clusters, no instances, no objects, no lights, no sky**.

**Sapien runs exactly this code** `[read S]`. `render_player_window S 0x801A80` → `render_structure_find_camera S 0x802BC0` → `render_view S 0x803110` → `render_visibility_compute_camera S 0x80C8A0` → `visibility_collection_setup S 0x6749C0`, decompiled identical to M. The Sapien camera outside the level therefore shows the view traversed from the last cluster it was in, with no sky, or nothing if it has never been inside.

### A3. The per-frame build

`render_view M 0x6A0160` → `render_visibility_compute_camera M 0x6A9CD0` → `visibility_collection_build(collection 0, flags, projection, 1 projection, sphere centre = camera, radius 1024.0, …) M 0x57A680` `[read]`.

**A3.1 Mode** (`visibility_collection_setup M 0x57CBF0`):

| Mode | When | Region |
|---|---|---|
| 0 portals | collection ≠ 0, or (flag `0x80` clear and `M 0x122FF80` clear); **and** projection count > 0 and (radius ≥ 3.0 or flag `0x100`) | `visibility_build_region_from_projections M 0x679DB0` |
| 1 sphere | the same gate, with no projection or a radius < 3 | `structure_clusters_in_sphere(cluster, centre, radius, 512)` `M 0x57D120`, one region cluster per hit, no volumes |
| 2 PVS | collection 0 with flag `0x80` (set from `M 0x122FF81`), or `M 0x122FF80` | `visibility_build_region_from_pvs M 0x67A1D0`: PVS of the camera cluster (with the door rule A3.5), each cluster given one volume = the whole frustum |

`M 0x122FF80` and `0x122FF81` have **no write and no address-taken xref** in M (they are .bss, so 0). In Sapien, `0x13C2A29` (the 0x122FF81 twin) is the console global **`debug_pvs_render_all`**, also .bss (0) `[read S: global table 0xF56484]`. The camera always uses **mode 0**.

**A3.2 The projection** (`render_visibility_build_projection M 0x6B3AE0`, 444 bytes) `[read]`:

| Offset | Content |
|---|---|
| +4 | world → view matrix; +56 view → world |
| +60..+92 | right, up, −forward (normalised) |
| +96 | camera position |
| +108 / +112..+124 | has near plane / plane = camera forward, d = dot(forward, position) + z_near |
| +132 / +136 | has far / far distance = z_far |
| +160 | screen rectangle, in tangent units (x/−z, y/−z), from the render projection (`src+104`) |
| +408 / +412 | convex-hull point count (≤ 4) / points (the rectangle's corners) |
| +144.. | the frustum as a visibility volume (`visibility_volume_build`) |

**A3.3 Traversal** (`M 0x679DB0` → seed `0x677970` → `traverse 0x677B70` → `merge 0x677640` → `build region 0x6773D0`) `[read]`:

1. **Seed**: working portal 0. Cluster = camera cluster; rectangle = projection +160; polygon = projection hull; depth 0; empty 512-bit portal set. It is queued.
2. **Pop** a working portal *w* (cluster *c*). For each `p` in `clusters[c].portals`:
   - `t = transform_portal(p)` (`M 0x6797D0`, cached per projection in a 512-bit "transformed" set). Portal vertices go to view space and are clipped to the frustum (`M 0x41E8B0`, epsilon 1/128, ≤ 64 points). Camera distance `d` to the portal plane (`collision bsp[0].planes[portal.plane index]`):
     - |d| ≤ 1/64: if the camera is inside the portal polygon (`M 0x678A80`) or clipped points > 0 → class **3**, else class **0**.
     - otherwise: 0 points → class **0**; ≥ 3 points → class **1** if d < 0, **2** if d ≥ 0; 1–2 points → class **3**.
     - Each point projects to (x·(−1/z), y·(−1/z)); it asserts z < −1e-4. Rectangle = bounds; depth = min(−z) (from FLT_MAX).
     - Class 3: if the camera is in the portal, depth = min(depth, 1/64) and rectangle and polygon = the **whole screen** (projection +160, +408/+412). Otherwise the rectangle grows by 1/256 on each side and the polygon becomes that rectangle.
     - Projection has a far plane and depth > far distance → class **0**.
   - Skip if `p` is already in *w*'s portal set, or **not active** (`visibility_portal_is_active`, §A3.5).
   - Class 1: requires `back cluster == c` and flag `one-way` (0x2) clear. Class 2: requires `front cluster == c` and `one-way-reversed` (0x10) clear. Class 3: requires `p` not among *w*'s ancestors. Class 0: skip. Port these tests as written.
   - The rectangles of *t* and *w* must overlap (inclusive).
   - Push a new working portal. Its polygon = `clip(w.polygon, t.polygon)` (`M 0x5E9960`, 2-D convex clip, epsilon 1e-4, ≤ 64 points). A failed clip (−1) copies *w*'s polygon. **≥ 3 points** accepts it: cluster = the other side of `p`, parent = *w*, portal = `p`, depth = t.depth, rectangle = bounds of the polygon, portal set = *w*'s ∪ {p}. It is added to the cluster's list and queued. Otherwise it is popped.
3. **Merge** (always on in MCC): for each cluster, for each pair of its working portals: if area(union of rectangles) ≤ 1.5 × (area(a) + area(b)), *a* merges into *b* (b.rect = union, b.depth = min).
4. **Region** (`M 0x6773D0` / `0x677060`): one region cluster per reached cluster (≤ 128, else "overflowed region clusters"). For each unmerged working portal, one **volume** = `visibility_volume_build(projection, rectangle)` (`M 0x67B540`). That is a pyramid from the camera through the rectangle's four corners: 4 side planes, the near plane (projection +112, or view (0,0,1,0)), the far plane at projection +136. It records the region cluster, depth, and entering portal plane. Volumes are **rectangles**, not the clipped polygons.
5. Region clusters are sorted (`M 0x51F3D0`).

Limits and overflows (each logged): stack 1,024, point pool 20,480 (< 64 left counts as full), queue 1,024, transform cache 512, region clusters 128, volumes 512.

**A3.4 Collecting** (`M 0x579E10`) `[read]`, per region cluster:

- The cluster bit is set in the visible-cluster vector (+544), with cluster → region index (+32).
- **Cluster geometry is not tested further**: if the section has subparts, it is added with item flags `0x3000`, plus `0x400` when the cluster is in the camera's planar fog, plus the depth-of-field sides (`0x4000` / `0x8000`, §A4).
- **Instanced geometry**: each index in `clusters[c].instanced geometry indices` not yet marked this frame is tested. The test is `visibility_collection_test_sphere(instance centre +60, radius +72, region cluster)` (`M 0x57D4D0` → `M 0x67B350`, sphere against that region cluster's volumes; mode 1 is a distance test; mode 2 always passes). Pass, or mode 2 → added and marked. An instance reached from a second cluster only adds that region.

**A3.5 PVS and doors**

- `structure_bsp_get_cluster_pvs M 0x4C3980` = regular PVS row. `…_closed_door_pvs M 0x4C3860` = second set if present, else regular.
- `M 0x4C3260` (PVS mode and `players.cpp`): if the cluster lacks `door portal` (0x2), it copies the regular row (and checks closed = regular, warning "close door pvs not same as regular pvs"). Otherwise it starts from the closed-door row and repeats to a fixed point. For each cluster in the set, each of its portals with `door` that is active: `set |= (closed(back) | closed(front)) & regular(camera)`.
- **Portal activation** (`visibility_portal_activation_initialize_for_new_structure_bsp M 0x57E5B0`, BSP-activation system "portal activation") `[read]`:
  1. All 512 bits are set active.
  2. `M 0x57DCB0`: for each portal with `door`, among objects in its back and front clusters, pick the nearest `machine` (type 7) whose definition `type` (+408) = `door` (0), whose bounding sphere overlaps the portal sphere (`centroid`, `bounding radius`), and that passes `M 0x528AA0` (sphere against the portal polygon). Portals are sorted by machine. Each mapped portal is set **inactive**, and the machine gets `first portal` / `count` (+486 / +488). `sbsp.portal=>device mapping` is cleared and rebuilt.
  3. Portals with `no-way` (0x8) are set inactive.
- `machine_update M 0x9051E0`, for door machines: each mapped portal is set active iff (power group flag 0x100 and power ≠ 0) or **position (+324) ≠ 0**. It also feeds sound occlusion from `door occlusion bounds`.
- A preview with doors at their initial state therefore has door portals **closed** unless the door starts open (2-h2 §10 gives the initial position).

**A3.6 Other collections** `[read]`

| Collection | Built by | Seed / projections | Mode | Intersected with the camera set |
|---|---|---|---|---|
| 0 camera | `M 0x6A9CD0` | camera cluster, 1 projection | 0 | — |
| 1 dynamic light | `render_lights M 0x6BB660` per visible light | light's cluster; projections from `M 0x8E8B30` (frustum / cube) | 0 (radius ≥ 3) or 1 | **yes**: flag 1 and camera collection pointer. A cluster or instance counts only if it is also in collection 0 |
| 2 shadow caster | `render_lightmap_shadow_object M 0x6BAF9A` | caster's projective light, 24 hull points | 0 / 1 | via its own arguments |

- Water: no traversal (sky-only reflection, 3-h2 §9).
- The 2003 mirror and cube-map views are gone (1-h2 §1.1).

### A4. What the result gates

| Consumer | Rule | Source |
|---|---|---|
| Cluster sections | Every region cluster's section, whole (subpart bits as 1-h2 §2.1) | `M 0x579E10`, `0x57B070` |
| Instances | Sphere against the region volumes of a visible cluster listing them | `M 0x579E10` |
| Objects: membership | `cluster_partition_reconnect M 0xAC6FE0`: `structure_clusters_in_sphere(location.cluster, centre, radius, 256)` (`M 0x529710`; 2003 `X 0x11EBC00`). The recursion goes through each portal of the current cluster whose plane is within the radius of the centre and whose polygon meets the circle of the sphere's cut. **Max 256** per datum in MCC (64 in 2003, `X 0x184EC0`). The same function serves lights | `M 0xAC6FE0`; `X 0x11E710` for the portal test |
| Objects: visibility | For each region cluster, its collideable and non-collideable objects: sphere (object +48 centre, +60 radius; shadow variant +80 / +92) against that cluster's volumes. Mode 2 passes all. Already-added objects only add the region | `M 0x579930`, `0x57C920` |
| Sky-owner objects | If the sky draws and `sky owner cluster[sky]` ≠ −1, that cluster's objects are added unconditionally. Kit: always −1 | `M 0x579930` |
| Lights | Collection 0 only: lights in each region cluster's partition, plus up to 4 player-attached lights | `M 0x579930` |
| Decals | Drawn per **visible cluster** of collection 0 (`render_visible_clusters_iterate M 0x6B4090` → collection +16) | `M 0x6B4090` |
| Decorators | **No cluster test**: box = camera ± 40 wu clipped to the camera projection's world bounds (+244), octree to 8 wu leaves, six-plane sphere test (radius 4√3), ≤ 256 cells | `M 0x6D07E0`, `0x6D0900` |
| Sky | The camera cluster's `scenario visible sky index` (1-h2 §4.2); suppressed when the camera is outside | §A2 |
| Fog queue | `scenario_fog_build_cluster_queue M 0x5834F0`: BFS from the camera cluster through **all** portals (ignores doors and visibility). A neighbour enters if `distance(camera, portal) < 10.0` (`M 0x529A70`); the distance kept is the minimum. ≤ 512 records of 24 bytes (cluster +0, distance +4) | closes digest §5 "queue distance rule" |
| Weather | Over collection 0's visible clusters with a `weather palette` entry whose `weather system` is set: the camera cluster gets weight −1.0. Other clusters get the minimum |distance| from camera to the planes of **the camera cluster's portals that touch them**, else 32,767 | `render_weather M 0x6ABA80` |
| Depth-of-field sides | With the DOF plane on (flag 0x200), each item is marked in-near (`0x4000`) or in-far (`0x8000`) by sphere side; not a cull | `M 0x57D360` |
| Effects, particles | Not read this round | — |

### A5. Culls on top

Object LOD and fade: 2-h2 §9. Transparent sort: 1-h2 §2.5. Instance pixel-size LOD (`M 0x6A92D0`, sphere radius < 0.13 → ×1.75, × a global): 1-h2 §2.1. No further gaps were read.

### A6. MCC against 2003

| | 2003 (`X`) | MCC (`M`) |
|---|---|---|
| Framework | `render_visibility_compute X 0xD38C0`: one region, then `render_visibility_find_clusters` / `_objects` | `visibility_collection` with collections 0/1/2, flags, sphere mode, DOF sides; lights through collection 1 ∩ camera |
| Working stack / queue | `static_stack_s<working_portal_s,128>`, `static_index_queue_s<short,128>`, polygon points inline | 1,024 / 1,024; points in a 20,480-point pool |
| Merge | Optional (`visibility_merge_working_portals`, .data = 1); without it, "geneology" | Always merged; no geneology call |
| Clusters per object | 64 | 256 |
| Cluster block | 180 B (2003 layout) | 216 B |
| Full-PVS debug | `render_use_full_pvs` | flag 0x80 from `M 0x122FF81` (Sapien `debug_pvs_render_all`), default 0 |
| Extra views | mirror + six cube faces (1-h2 §1.1) | none |

### A7. What the previewer's engine must provide

| Query | Reads | Rule |
|---|---|---|
| Point → leaf | `collision bsp[0].bsp3d nodes`, `planes` | Standard Halo 2 bsp3d descent from node 0 (`M 0x4BFE90`, not re-reduced this round) |
| Leaf → cluster | `leaves[leaf].cluster` | |
| Camera fallback | per-view last leaf / cluster, initial −1 | §A2 |
| Portal transform | portal `vertices`, `plane index` → `collision bsp[0].planes`; view matrix; frustum | §A3.3 classes, 1/64 and 1/256 epsilons, frustum clip ε = 1/128 |
| 2-D convex clip | two ≤ 64-point polygons, ε = 1e-4 | `M 0x5E9960` |
| Merge, volume build | rectangles; camera, near, far | §A3.3 steps 3–4 |
| Sphere against volume | 6 planes per volume | `M 0x67B350`, not re-reduced; a conservative sphere-plane test is the natural port `[inferred]` |
| Clusters in sphere | portals, planes, vertices | `X 0x11E8C0` / `0x11E710`: plane distance < r, then circle-in-hull |
| Portal activation | portal flags, machine placements, `device_machine.type` and position | §A3.5 |
| PVS (optional, debug parity) | `cluster data`, both halves | §A3.5 |

---

## Part B — What Sapien shows

### B1. BSP on open

| Item | Rule |
|---|---|
| Open path | `editor.cpp S 0x44A76E` → `game_options_new S 0x5E89F0` (memset 0, game mode = 1) → `main_game_change S 0x48A890` → `main_game_start S 0x48CEA1` → `scenario_load_initial_structure_bsp(options+688) S 0x5BEBD0` |
| Initial BSP | Options +688 is zero after `game_options_new`, and no word write to +688 was found (searched all `mov word ptr [reg+2B0h]` in S). So **structure bsp 0** `[read S]` |
| Switching | `ide_frame_switch_bsp_command S 0x463D19` (`ide_frame.cpp` 1327): the user picks from a list of `structure bsps` → `scenario_switch_structure_bsp S 0x5BECD0` → "switched bsp to %s". Map reset keeps the current BSP while `editor_is_interactive` (`S 0x48CDD7`) |
| More than one at once | **No**: one `global_structure_bsp`, the same switch path as the game (1-h2 §10) |
| Camera's initial place | Not read (editor persistence `map_editor_camera_point`, `editor_persist.cpp`) |

### B2. Placements Sapien creates

| Item | Sapien | Game |
|---|---|---|
| Resource merge | Same `scenario_postprocess` path (3-h2 §10, 2-h2 §1.1) | same |
| BSP test | `scenario_object_belongs_on_current_bsp(type, placement, show_not_automatic) S 0x9DCD10`: `not automatically` (0x1) clear or the option set; then `manual bsp placement` → that BSP's bit in `manual bsp flags` (+38); else `origin bsp index` (+44) NONE or current, or named, or `created_at_map_load` (`S 0x9DD010` = `not automatically` clear and (always-created or named or runtime policy ≠ origin)) | Map load and BSP activation (2-h2 §1.5); the predicates match `[read S]`, M twins `[inferred]` |
| Runtime policy | `S 0x9DA680`: source editor + `default`: always placed if no origin BSP or type ∈ mask `0x181F` (biped, vehicle, weapon, equipment, garbage, crate, creature), else origin BSP | 2-h2 §1.4, same |
| Editor option | `editor_scenario_object_refresh S 0x9DBA70` (per placement) passes byte `S 0xF057F0` (.data 0, set from an options dialog, `S 0x42F516`) as `show_not_automatic`. **Default: `not automatically` placements hidden** | — |
| `never placed` (0x40) | Not tested in the refresh path. An editor create path (`S 0x47F52E`) accepts a placement with 0x40 even if it fails the BSP test; meaning not settled | gate (2-h2 §1.5) |
| Scripts | `run_game_scripts` (`S 0xF2A770`) is set to `!editor_is_interactive()` at hs init (`S 0x664E10`). **Off by default in interactive Sapien**; menu command 32870 toggles "game scripts enabled/disabled" (`S 0x492E75`). With it off, the hs thread updater (`S 0x665460`) still runs threads of kind 2 `[inferred: console or runtime evaluation]` |
| AI, netgame equipment, starting locations, netgame flags, cinematics, script objects | Not created as objects by anything read. Game mode 1 means no multiplayer engine, so no netgame equipment `[inferred]`. AI placement in Sapien not read | 2-h2 §1.7, §8 |

### B3. World content and render defaults

- Sapien's world render is the game's: the same `render_player_window` / `render_view` / visibility code `[read S]`.
- Console defaults `[read S: global table]`:
  - 1: `render_environment`, `render_objects`, `render_instanced_geometry`, `render_sky`, `render_fog`, `render_patchy_fog`, `render_lens_flares`, `render_decals`, `render_particles`, `render_decorators`, `render_water_enable`, `render_weather_enable`, `render_light_traversal`, `render_default_lighting_automatic`.
  - 0 (.bss): `render_default_lighting`, `debug_pvs_render_all`, `debug_structure`, `render_old_dof`, `render_comment_flags`, `debug_trigger_volumes`.
- What `render_default_lighting_automatic` does was not read.
- Content Sapien draws that the game does not: editor overlays only (B5). Nothing else was found.

### B4. Devices and animation in the still view

Devices are placed by the shared `device_place`, so 2-h2 §10's initial values hold. With scripts off, nothing drives device groups. **Door portals stay closed** unless the door starts open (§A3.5). `machine_update` does run, so automatic doors could open if a unit came near `[inferred]`.

### B5. Editor overlays (names from Sapien's console globals; default 0 unless stated)

`render_comment_flags` (+ `_text`, `_look_at`), `debug_trigger_volumes`, `debug_objects` family (bounding spheres, names, indices, devices, machines …), `debug_instanced_geometry` (+ spheres, names, collision), `debug_structure` (+ `debug_structure_automatic` = 1), `render_debug_structure_cluster_visibility`, `…_cluster_fog`, `…_fog_plane(s)`, `debug_fog_planes`, `debug_cluster_index`, `debug_leaf_connection_index`, `debug_pvs`, `debug_pvs_activation`, `debug_decals`, `debug_lights`, `debug_object_lights`, `render_debug_decorators` (+ octree / visibility), `render_model_markers`. Placement markers, netgame flags and starting points are drawn by the editor's object-type views (`scenario_object_*` classes); their defaults were not read.

---

## Part C — Open items and features

### C1. Lists or strips — **closed: lists**

- The rasteriser picks topology 5 (strip) only if render-visible flag `0x200` is set **and** part flag bit 3 (`override triangle list`) is clear; otherwise 4 (list) `[read M 0x949950]`.
- Structure and instance records get their flags from `visibility_collection_get_section_flags M 0x57C0A0` (`| 0x40` for clusters, `| 0x1048` or `0x1009` for instances). That function can only produce bits 0x1, 0x2, 0x4, 0x10, 0x20, 0x80, 0x100 and 0x4000, **never 0x200** `[read]`. Only object sections (`M 0x5790A0`) can carry it.
- `[tag: find]` Every part in all 96 kit sbsp (38,491) and their lightmap tags (41,832) has `override triangle list`: flags 0x000A / 0x000B / 0x000E / 0x000F / 0x001A.
- `strip indices` are triangle lists.

### C2. Resource merge — **closed**

Table `M 0xE471D0`: 16 pointers, each to {name, group tag, then 24-byte fields terminated by type 7}. A field is {type, block definition, scenario offset, resource offset, —, comparator} `[read]`.

| Field type | Merge action (`scenario_resource_copy_fields M 0x4BD9C0`) | Remap before copy (`M 0x4BDE30` → `M 0x556C30` rewrites every index in the resource tag that points at the block) |
|---|---|---|
| 0 long | dest = max(dest, src) | — |
| 1, 2 block | clear dest, copy src | — |
| 3 data | copy + data postprocess proc | — |
| 4 block, append | copy src after dest | old → old + dest count |
| 5 reference only | none | old → index of the dest element that compares equal (comparator `0x4BC150`: same `structure bsp` path), else −1 |
| 6 block, unique | append src elements not found in dest | old → matching dest index (names: 32-char compare `0x4BC210`; folders: name compare `0x4BC230`), else the next new index |

Common fields of the object types (`*cen` scenery, `*ipd` bipeds, `*ehi` vehicles, `*qip` equipment, `*eap` weapons, `*sce` sound scenery, `*igh` lights, `dgr*` devices, `*rea` creatures):

| Type | Block | Scenario offset |
|---|---|---|
| 6 | `object names` | +116 |
| 4 | environment objects | +104 |
| 6 | `editor folders` | +1352 |
| 5 | `structure bsps` | +828 |

Per resource:

| # | Group | Blocks copied (type 2 unless noted) → scenario offset | `object_salts` (type 0, scenario +1032 + 4k) |
|---|---|---|---|
| 0 | `*cen` | scenery +128, palette +140; crates +1188, palette +1200 | 6, 11 |
| 1 | `*ipd` | bipeds +152, palette +164 | 0 |
| 2 | `*ehi` | vehicles +176, +188 | 1 |
| 3 | `*qip` | equipment +200, +212 | 3 |
| 4 | `*eap` | weapons +224, +236 | 2 |
| 5 | `*sce` | sound scenery +332, +344 | 10 |
| 6 | `*igh` | light volumes +356, palette +368 | — |
| 7 | `dgr*` | device groups +248, machines +260, palette +272, controls +284, +296, light fixtures +308, +320 | 8, 7, 9 |
| 8 | `dec*` | decal palette +488, decals +476 | — |
| 9 | `cin*` | cutscene flags +744, camera points +756, recorded animations +416 | — |
| 10 | `trg*` | trigger volumes +404; object names (type 6) | — |
| 11 | `clu*` | cluster data +1020, background sound palette +924, sound environment palette +936, weather palette +948, atmospheric fog palette +1228 | — |
| 12 | `/**/` | comments +92 | — |
| 13 | `*rea` | creatures +1292, +1304 | 12 |
| 14 | `sslt` | structure bsp lighting +1340 | — |
| 15 | `dc*s` | decorators +1280 (type 1), decorator palette +1316 | — |

- After all 16, `object names`, environment objects and `editor folders` are compacted: elements no placement references are removed and indices fixed (`M 0x5582D0` / `0x5589F0`, bit vectors of 640, 4,096 and 32,767 entries) `[read; compaction body not reduced]`.
- **For the previewer**: a placement's `origin bsp index` and `manual bsp flags` refer to the *resource's* `structure bsps` order until remapped by BSP path. Name indices only need to stay "set or NONE" for the always-created test.

### C3. Object light sample — **reduced**

**Rays** (`object_lights_sample_lightmap_rays M 0x8FD7E0`) `[read]`:

- Flag bit 0 → 5 rays (−10,0,0), (10,0,0), (0,−10,0), (0,10,0), (0,0,−40). Otherwise 1 ray (0,0,−10), or a caller ray with flag 4.
- Start = position − 0.001·ray. Rays stop at the first that does not return 2.
- `object_lights_cast_ray M 0x52AF60` collides with flags `0x0480090D`, or `0x4480090D` when the caller flag is set, ignoring the object itself.
  - Structure or instance hit → `structure_hit_find_render_triangle`.
  - Object hit: unless it is scenery with a non-lightmapped policy (`M 0x901440 ≠ 2`), → `object_hit_find_render_triangle` when the object has collision ↔ render data; else re-cast with `0x04800005` (no objects).
  - A failed lookup on a surface with bit 1 advances the start by 0.01 along the ray and retries, up to 3 times.

**Structure hit → triangle** (`M 0x52A910`):

| Hit | Path |
|---|---|
| Structure | collision leaf → `sbsp.leaves[leaf]` (cluster, refs) → `clusters[cluster].cluster data[0]` |
| Instance | instance (+464) → definition (+452) → its `render leaves` (+236) / `surface references` (+248); hit point to local space (`M 0x4BA0D0`) |

- For each surface reference: the bsp3d node's plane must equal the hit plane (`& 0x7FFF`). Fetch `strip indices[strip index .. +2]`, their three positions, and do a point-in-triangle test with barycentrics (`M 0x41F0B0`) → out (cluster, instance, part, …, **lightmap triangle index**, barycentric u, v).
- `[tag]` `strip index` = 3 × `lightmap triangle index` on 392 sampled references (ascension, 07a `high_2`). After the load-time swap the section is the lightmap copy (`scenario_structure_bsp_merge_lightmap_geometry M 0x410320` replaces `clusters[i].cluster data` and instance definitions' render data), and both indices address its triangles.

**Surface sample** (`object_lights_sample_surface M 0x8FDB70`), structure branch:

1. Part = `section.parts[part]`. Transparent (type 4, 5) → return 0; with the caller flag the record is direction (0,0,−1) and colours = sentinel.
2. Lightmap image: cluster → `ltmp groups[0].cluster render info[cluster]` (+60, 4 B: bitmap index, palette). Instance with `lightmapping policy` (+86) ≠ 0 → per-vertex path (`M 0x8FFF90`, bucket colours). Else `instance render info[i]` (+108).
3. Lightmap UV: the `primary lightmap texcoord` stream of the triangle's three vertices (vertex buffer declaration 29, or 30 compressed), at index `3 × lightmap triangle index`. uv = v0 + (v1 − v0)·u + (v2 − v0)·v (`M 0x8FCB80`). Sample the lightmap texel (`M 0x900600`).
4. Base-map UV likewise (`M 0x8FC990`). Sample the material shader's base map (`sbsp.materials[part.material]` → `M 0x5D9EE0`, `M 0x8FFEB0`). If that fails, grey 0.5.
5. Incident direction interpolated (`M 0x900A10`).
6. Out: direction +0, **diffuse-texture colour** packed +12, **lightmap colour** packed +16, both clamped to [0, 1].

**Object branch** (hit object): the hit's render model (+12), section (+20), triangle (+36).

- If the model has PRT data (+160): sample through `M 0x6CBD60`, with compressed vertex positions when the format code is 56.
- Then a per-vertex colour (`M 0x900750`) and direction (`M 0x900A10`). The two colours combine by luminance (0.30, 0.59, 0.11): either one is used alone if the other's luminance ≤ 1e-4, else their sum clamped, with a weighted direction.
- The PRT sample `M 0x6CBD60` itself was not reduced.

### C4. Dynamic lights on structure; `MGS2` light volumes

- `render_lights M 0x6BB660`: per visible light, builds collection 1 (§A3.6), submits its visible sections (structure clusters and instances included), then `rasterizer_render_light M 0x6B9840`.
- Layers run in the order **10, 11** (shadow buffer generate / apply, only when the light casts shadows, layers 10 and 11 enabled, and light +248 > 0), then **14, 12, 13** (albedo, diffuse, specular), all on collection 1 `[read]`.
- Structure parts therefore get dynamic light through their template's layer 12–14 passes. Structure templates carry `lightaccum_*` vertex shaders (§C6).
- `MGS2` (`light_volume`): 43 kit tags under `objects\…` and `effects\…`, referenced from `light`, `object` and `effect` definitions `[tag]`. They are effect and object attachments, not structure. `rasterizer_light_volumes.cpp` was not read.

### C5. Weather draw; screen effects

- Weather: cluster weights as in §A4. The per-system draw calls `M 0x6AC660`, `M 0x6ACD90`, `M 0x6AACA0` and a full-screen pass (`rasterizer_fullscreen_pass_draw`); located, **not reduced**.
- No kit BSP counted has a weather palette.
- Screen effects: **not reached**.

### C6. Vertex-shader leaf names `[tag: shader → shader_template → shader_pass → vertex_shader, over all materials of ascension, 07a (9 BSPs), 03a]`

48 templates. Vertex shaders:

| Family | Leaf names |
|---|---|
| lightmap | `lightmap_perpixel`, `_env`, `_tex`, `_tex_detail`, `_tex_detail_blend`, `_tex_env`, `_tex_env_stencil`, `_tex_mark`, `_tex_mark_stencil`, `_tex_stencil`; the same ten for `lightmap_pervertex*` and `lightmap_dynamic*` |
| fog, PRT | `fog_planar`; `sh_dynamic` |
| lightaccum | `lightaccum_frustum`, `_no_specular`, `_no_specular_gel`, `_no_specular_gel_tex`, `_no_specular_tex`, `_tex`, `_tex_first_person`, `_tex_first_person_change_color`; `lightaccum_sphere_diffuse`, `_diffuse_tex` |
| shadow | `shadow_buffer_generation`, `_cinematic`, `_lightmap`; `shadow_buffer_application_1tap`, `_3tap`, `_cinematic`, `_lightmap` |
| stencil | `stencil_emissive`, `stencil_env`, `stencil_env_bumped_tangentspace`, `stencil_env_super_fast`, `stencil_light_specular_tangentspace_sphere`, `stencil_texture` |
| transparent, water | `transparent_generic_default`, `transparent_generic_reflection`, `transparent_generic_reflection_sky`; `water_edge_blend`, `water_pool`, `water_pool_static` |

Sky (all kit `.sky` render models: 174 shaders over 10 `sky_*` templates): `transparent_generic_default_sky`, `transparent_generic_reflection`, `transparent_generic_reflection_sky`. Per-pass mapping list: scratch `vs_bsp.txt` (not kept).

### C7. Digest §8 "settle later" items closed in passing

- Fog gather queue distance rule (§A4).
- Weather portal-distance rule (§A4).

---

## What stays open, and what would settle it

| # | Item | Settled by |
|---|---|---|
| 1 | Sphere-against-volume test exact form (`M 0x67B350`) and frustum polygon clip (`M 0x41E8B0`) | Reduce both; a conservative port is safe meanwhile |
| 2 | Point-in-portal test for class 3 (`M 0x678A80`) | Read it |
| 3 | Sapien's initial camera position | `editor_persist.cpp` persist type `map_editor_camera_point` |
| 4 | Sapien `never placed` (0x40) handling in `S 0x47F52E`; label of option `S 0xF057F0` | Read `S 0x47F52E` callers; the options dialog resource (control IDs 1030–1034) |
| 5 | Which hs thread kind runs with scripts off (kind 2) | hs thread type enum in `hs_runtime.cpp` |
| 6 | AI in Sapien | `ai_initialize_for_new_map` in S |
| 7 | Resource compaction body (`M 0x5589F0`) | Read it; not needed to draw |
| 8 | Object-hit PRT sample `M 0x6CBD60`, bucket per-vertex path `M 0x8FFF90` | Reduce |
| 9 | Weather particle draw (`M 0x6AC660`, `0x6ACD90`, `0x6AACA0`); screen effects | Read; no kit BSP counted uses weather |
| 10 | `MGS2` light volumes (`rasterizer_light_volumes.cpp`) | Read; effect and object attachments only |
| 11 | `render_default_lighting_automatic` in Sapien | Find its reader through the global table |
| 12 | Effects and particles against visibility (`render_particles_use_visibility`) | Read the particle submit |
