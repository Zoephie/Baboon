# 5 — Halo 3: ODST (MCC): visibility, what Sapien shows, thin evidence

Round 4. Sources: ODST MCC game `atlas_tag_test.exe.i64` (M), ODST MCC `halo3odst_mcc_tool.exe.i64` (T, opened by
this study for the first time), Ares (A, 2014 Halo 3; names and structure only), kit tags under
`~/Halo/halo3odst_mcc/tags` read with `blam-tag-shell` (`[tag]`). Marks: `[read M:addr]`, `[read T:addr]`,
`[read A:file]`, `[tag]`, `[inferred]`. Halo 3's camera visibility is **not** on record in the earlier reports
(1-h3 cites Ares `visibility_portal_traversal.cpp` only for seams and fog), so Part A is a full account; where ODST
was compared with Ares line by line and matched, the text says "same shape as Ares".

No incident: neither database crashed. Hex-Rays succeeded on every function asked of it except
`0x1402F7BF0` (returned nothing); that one was read as its call sequence. Every database was closed with a save
(names only); `bridge.py ls` shows no ODST database open.

## Short answers

| Question | Answer |
|---|---|
| What decides what the camera draws? | A **portal traversal with frustum clipping**, every frame, from the camera's cluster. The zone-set PVS is **not** used for camera drawing unless the debug globals `debug_pvs` or `debug_pvs_render_all` are set (A.3). |
| Data it needs | sbsp `clusters[]/portals`, `cluster portals[]` (back/front cluster, plane index, flags, vertices), collision-BSP `planes` (normal or large BSP), sbsp `leaves[]/cluster`, `clusters[]/seam indices` + sbsp `seam identifiers[]/cluster mapping` for BSP-to-BSP links, scenario `zone set pvs[]/structure bsp pvs[]/cluster audio bitvector` + `cluster audio cluster neighbors`, `portal=>device mapping` for doors. **All present in loose kit tags** on `h100` and `sc110` (A.1). |
| Camera's cluster | Point query down the collision BSP3D of each active BSP in index order (both 8-byte normal and 12-byte large node layouts), leaf → sbsp `leaves[leaf].cluster`. Outside every BSP: keep the **last valid cluster** (clamped), so drawing continues from it (A.2). |
| Per-frame build | Breadth-first over portals; each portal is projected to the camera's 2D plane, clipped against the near plane, and its convex hull intersected with the parent's hull; ≥ 3 points survive → the far cluster is reached. Caps: 256 working portals, 5,120 hull points, 128 clusters, 512 volumes, 6 projections. Closed doors deactivate their portals (A.3). |
| What it gates | Cluster parts (per-part MOPP query against the cluster's volumes), instances (bucket list of each visible cluster's mesh, sphere test), objects and lights (cluster partitions, sphere test), sky (object attached to clusters by `attached sky index`), decals (cluster refs), decorators (visible clusters) (A.4). |
| Several BSPs | All BSPs of the active zone set are traversed together; clusters on a seam hand the same clipped portal to the matched cluster of the other BSP. The hub's 3-of-11 set is chosen by **scripts** (`switch_zone_set`, zone-set trigger volumes); a launch with no insertion starts in zone set 0 (A.5). |
| Sapien's opening zone set | Not establishable from these binaries: the editor picks it. The game code the editor shares starts at `initial_zone_set_index` (0 by default) and switches through `editor_switch_zone_set` (B.1). |
| Startup scripts in the editor | **Do not run**: `g_run_game_scripts = !game_in_editor()` `[read M:0x14044ABD0]` (B.2). |
| The hub at start-up | 266 of 3,934 placements are automatic. The startup script creates objects **per active BSP by editor folder** (`h100_<bsp>_create`): 26 (oni) to 625 (050) placements per BSP (B.3). |
| Contradiction 6 (decal origin) | **+0.1 × up is applied in ODST too**, in the tag game at BSP activation (`0x14064EE70`) and in the tool (`0x140B51280`) (C.1). |
| Contradiction 5 (decorator bytes) | Both reports are right **for their game**: ODST's tool and tag game pack clamp 65,535, signed-byte quaternion, tint × 255, no light raycast (C.1). |

---

## Part A — Visibility

### A.0 Function map (names written into M this round)

| M address | Name | Ares counterpart |
|---|---|---|
| `0x14065A810` | `c_visibility_collection__compute` (prepare, shape choice, setup inlined) | `visibility_collection.cpp:149, :321` |
| `0x140956100` | `render_camera_visibility_compute_mcc` (camera call site) | — |
| `0x14094B080` | `render_camera_build_visibility_projection` | — |
| `0x140919E50` | `c_world_view__get_starting_cluster` | `render/views/render_view.cpp:306` |
| `0x1402F5380` / `0x1402F70B0` / `0x1402F52D0` | `scenario_cluster_reference_from_point` / `scenario_leaf_index_from_point` / `…_from_leaf_index` | `scenario/scenario.cpp:734, :825` |
| `0x140501D50` | `bsp3d_test_point` (normal and large BSP) | `physics/bsp3d` |
| `0x14082CEA0` | `visibility_build_region_from_projections` | `visibility_portal_traversal.cpp:258` |
| `0x14082AB60` | `build_working_portal_stack_traverse_portals` | `:707` |
| `0x14082C7F0` | `s_transformed_portal_cache__transform_portal` | `:449` |
| `0x14082A770` | `build_working_portal_stack_add_working_portal_to_region` | `:979` |
| `0x14082DDA0` | `visiblility_find_best_initial_cluster_reference` | `:1115` |
| `0x14082D9E0` | `visibility_build_region_from_pvs` | `:350` |
| `0x14082F120` | `visibility_volume_build` | `visibility_projections_and_volumes.cpp:51` |
| `0x140831E50` / `0x140833210` / `0x140832AC0` | collect structure / generate subparts / cluster parts | `visibility_collection_structure.cpp:124, 270, 325` |
| `0x140830A20` | `c_visibility_collection__collect_objects_and_lights_from_regions` | `visibility_collection_objects.cpp:123` |
| `0x1406380F0` / `0x140637620` / `0x140740020` | `structure_clusters_in_sphere` / `sphere_intersects_cluster_portal_internal` / circle-in-polygon | `structures/structures.cpp:188` |
| `0x140509090` / `0x1405088B0` | `structure_seams_connected_cluster_references_get` / `structure_seams_connect` | `structures/structure_seams.cpp:433, :233` |
| `0x1405108B0` / `0x140510940` / `0x140510800` / `0x14050FED0` | portal activation: is active / set / init for new BSP / door search | `visibility_portal_activation.cpp` |
| `0x140506270` | `structure_bsp_compute_cluster_active_pvs` | `structure_bsp_definitions.cpp:253` |
| `0x14038C6B0` | `game_compute_pvs` | `game/game.cpp:3416` |
| `0x1404F8CC0` … `0x1404F4E70` | zone-set PVS validate / rebuild family (A.1.3) | `scenario_pvs` (not in Ares as a builder) |
| `0x1402F7BF0` | `scenario_switch_structure_bsps_mcc` (BSP activation sequence) | — |

### A.1 Data

#### A.1.1 Blocks the camera path reads `[read M]`, with counts `[tag]`

| Block (field names as in the kit) | Read by | `h100` (11 BSPs) | `sc110` (8 BSPs) |
|---|---|---|---|
| sbsp `leaves[]/cluster` (1 byte) | leaf → cluster `[read M:0x1402F52D0]` | 23 – 41,752 per BSP | 773 – 55,182 |
| sbsp `resource interface/raw_resources[0]/raw_items/collision bsp` **or** `large collision bsp` (`bsp3d nodes`, `planes`) | point query, portal planes | 7 BSPs large, 4 normal | 2 large, 6 normal |
| sbsp `clusters[]/portals[]` (short indices; cluster element 280 bytes, block at +60) | traversal | every cluster has portals except `h100_100` (1 cluster) and `h100_shaft` (1 cluster, 0 portals) | all have portals |
| sbsp `cluster portals[]`: `back cluster` (= `cluster_indices[0]`), `front cluster` ([1]), `plane index`, `centroid`, `bounding radius`, `flags`, `vertices[]` (40 bytes, sbsp +112) | traversal, sphere flood | 0 – 250 per BSP; flags seen: `door` (16–65), `no-way` (6–96) | 7 – 137; `no-way` 2–26, `door` 18 |
| sbsp `clusters[]/seam indices[]` (byte) + sbsp `seam identifiers[]/cluster mapping[]` (`cluster index`, `cluster center`) + scenario `structure seams` (`stse`) | BSP-to-BSP cluster links | 76 seam identifiers in every BSP; 0–25 cluster mappings per BSP, equal to the clusters' seam-index count | 11–12 seams; 0–10 mappings |
| scenario `zone set pvs[]` (`structure bsp mask`, `version`, `flags`, `bsp checksums[]`, `structure bsp pvs[]`, `portal=>device mapping[]`) | validity check, audio clusters, doors, sky | 16 entries, all `version 9`, **checksums equal the sbsps' `import info checksum` in all 16** | 7 entries, all valid |
| `structure bsp pvs[]/cluster audio bitvector`, `cluster audio cluster neighbors[]` | traversal (audio-cluster rule, A.3.3) | all bits 0 (no `audio_cluster` cutscene flags) | 4 bits set in one BSP; cutscene flags `audio_cluster_01…04` |
| `structure bsp pvs[]/attached sky indices`, `visible sky indices`, `mutiple skies visible bitvector` | sky object's clusters (A.4), sky lighting | attached: −1 in district BSPs, 0 in the 14 `h100_shared` clusters; visible: 0 in 79 of `h100_050`'s 112 clusters | — |
| `portal=>device mapping[bsp]/device portal associations[]` (`device id`, `first game portal index`, `game portal count`) + `game portal to portal map[]` | closed doors (A.3.5) | e.g. pvs 13, BSP 3: 18 associations | — |

Not read by the camera path (method: callee walk of `0x14082CEA0`, `0x14082AB60`, `0x14082A770`, `0x14065A810`):
the PVS bit vectors themselves (`cluster pvs`, `cluster pvs doors closed`), sbsp `sky owner cluster`,
`leaf map leaves`/`leaf map connections` (0 elements in `h100_000`), cluster `flags`.

#### A.1.2 Where empty data would be built

Nothing the camera path needs is empty in the two levels counted. The only runtime-built pieces are:

| Piece | Builder | Rule |
|---|---|---|
| Seam runtime table (64/128 seams × 32 clusters, 644-byte entries in TLS) | `structure_seams_connect` `[read M:0x1405088B0]`, same shape as Ares | For each BSP as it activates, for each `seam identifiers[s]/cluster mapping[k]`: the seam's two slots take the first two BSPs that reference it (a third is an error); the seam identifiers (four longs) must match between the two BSPs; a cluster of the second BSP is paired with the first BSP's entry whose `cluster center` lies within **0.2** (squared distance < 0.04); unmatched entries are appended (≤ 32). |
| Active-portal bit vectors (1,024 bits per BSP) | `portal_activation_initialize_for_new_structure_bsp` `[read M:0x140510800]` | All set on activation, then the door search (A.3.5). |
| Zone-set PVS (when stale) | A.1.3 | — |

#### A.1.3 Zone-set PVS: validity and rebuild (ODST tag game and tool)

`scenario_switch_structure_bsps_mcc` `[read M:0x1402F7BF0]` calls, after the BSPs load and their cluster data,
cubemaps and seams are built, `scenario_zone_set_pvs_prune_and_attach_mcc` `[read M:0x1402FA810]`:

1. Delete `zone set pvs` entries whose mask no zone set uses; delete duplicates of a mask.
2. Point the active zone set's `pvs index` at the entry with its mask, creating an empty one if none.
3. `scenario_zone_set_pvs_validate_or_recompute_mcc` `[read M:0x1404F8CC0]`: valid when `version ≥ 9`,
   `bsp checksums.count = popcount(mask)` and every checksum equals that sbsp's first long (`import info
   checksum`). If not valid (or flagged built-with-PVS-disabled while PVS building is now on), log
   *"recomputing zone set (%d) pvs"* and rebuild:
   * `pvs_building_disabled` set (`0x143458E58`): every bit of `cluster pvs` and `cluster pvs doors closed` = 1;
     entry flag bit 0 set.
   * otherwise `scenario_zone_set_pvs_build_cluster_rows_mcc` `[read M:0x1404F7DB0]` ("building pvs"): per
     cluster, `scenario_pvs_build_cluster_row_by_portal_flow_mcc` `[read M:0x1404F5370]` runs a portal-to-portal
     flow (portal plane oriented away from the source cluster, portal polygons clipped against each other,
     seams followed with the 64-entry seam list) twice, doors open and doors closed. The clipping inner loop
     (`0x140742260`) was not read.
   * `version := 9`; checksums rewritten.
4. Always: `scenario_zone_set_pvs_build_sky_indices_mcc` `[read M:0x1404F63F0]`: `attached sky indices[c]` =
   cluster `scenario sky index`; candidate skies of `c` = the attached skies of every cluster in `c`'s PVS row
   (≤ 8; more sets the `mutiple skies visible` bit and logs *"cluster #%d#%d can see more than %d skies"*);
   `visible sky indices[c]` = the candidate with the greatest weight, accumulated by a portal flood whose
   weights come from portal polygon areas (`0x1403112B0`, `0x1404F4A30`; inner rule not read). Any index not
   valid for scenario `skies` becomes that BSP's `structure bsps[]/default sky`. While lightmapping
   (`game_is_running_lightmap`, `0x14038F450`) the visible indices are copied over the attached ones.
5. Unless lightmapping: `scenario_zone_set_pvs_build_audio_clusters_mcc` `[read M:0x1404F4E70]`: a cluster is an
   **audio cluster** when a scenario `cutscene flags[]` element whose name **begins with `audio_cluster`** has its
   `position` inside it (point query on that BSP); `cluster audio cluster neighbors[c]` = the portal neighbours of
   `c` that are audio clusters.

The tool has the same family: *"recomputing zone set (%d) pvs"* `[read T:0x1409F5110]`, *"building pvs"*
`T:0x1409F4200`, sky indices `T:0x1409F2840`, *"audio_cluster"* `T:0x1409F12C0`, and *"building portal
connectivity"* `T:0x1408F4C20` (string anchors; bodies not diffed).

A previewer can skip all of this for loose kit tags: every entry counted is valid. It needs only steps 4–5's
outputs, which are present.

### A.2 Where the camera is

`c_world_view__get_starting_cluster` `[read M:0x140919E50]` (same as Ares `render_view.cpp:306`):

1. `scenario_cluster_reference_from_point(camera position)` `[read M:0x1402F5380]`: for BSP 0…15 in the active
   mask, `leaf = bsp3d_test_point(collision bsp, root 0, point)`; first BSP with a leaf wins; cluster =
   `leaves[leaf].cluster` (sbsp +52, 1-byte elements).
2. Found → remember it, flag "not using stored cluster".
3. Not found (outside every BSP) → flag "using stored cluster"; BSP = the stored BSP if still active, else the
   first active BSP; cluster = min(stored cluster, that BSP's cluster count − 1). **The traversal still runs from
   that cluster**, so the view keeps drawing what that cluster sees.

`bsp3d_test_point` `[read M:0x140501D50]`; the collision BSP is `raw_resources[0]/raw_items/collision bsp[0]` when
that block has one element, else `large collision bsp[0]` (`0x1404E4C10`; asserts that exactly one is set):

| Layout | Node | Walk | Leaf |
|---|---|---|---|
| Normal (`collision bsp`) | 8 bytes: `short plane`, 24-bit signed `back child` (bytes 2–4), 24-bit `front child` (bytes 5–7) | `d = dot(plane.n, p) − plane.d`; `d ≥ 0` → front, else back; loop while bit 23 of the child is 0 | `child & 0x7FFFFF`; −1 = outside |
| Large (`large collision bsp`) | 12 bytes: `long plane`, `long back`, `long front` | same | loop while child ≥ 0; leaf `child & 0x7FFFFFFF`; −1 = outside |

Planes are 16 bytes (`n.x, n.y, n.z, d`) in the BSP's `planes` block. Portal `plane index` indexes the same block.

### A.3 The per-frame build

#### A.3.1 Shape choice `[read M:0x14065A810]` (= Ares `prepare_collection_for_build`)

Collection flags (Ares enum, same bits in ODST): 6 `use pvs`, 7 `force frustum`, 8 `single cluster only`.

| Condition | Shape |
|---|---|
| collection type camera (0) and (`flags & 0x40` or `debug_pvs` `0x1440B6415`) | **PVS** |
| projection count 0, or (sphere radius < **3.0** and not `force frustum`) | sphere (flood by `structure_clusters_in_sphere`) |
| otherwise | **projections** (portal traversal) |

The camera passes type 0, one projection, sphere radius 1024, flags `0x40` only when `debug_pvs_render_all`
(`0x1440B6416`) is set, plus bit 8 from its view flag `0x400` `[read M:0x140956100]`. So **the normal camera is
the projections shape**. If the initial cluster is NONE, the cluster of the sphere centre is used.

#### A.3.2 The projection `[read M:0x14094B080]`

Built from the render camera: basis = camera forward/up/left (right-handed, asserted), origin = camera position,
`near bounded`, near distance = camera `z_near`, near plane through `position + forward × z_near`, `far bounded`,
far distance = camera `z_far`, frustum bounds = the camera's tangent-space rectangle, convex hull = its four
corners; `visibility_volume_build` makes the root volume.

#### A.3.3 Traversal `[read M:0x14082CEA0, 0x14082AB60, 0x14082C7F0]` — same shape as Ares

```
initial = find_best_initial(cluster): if the cluster is an audio cluster, move to the first portal
          neighbour that is not one
per projection:
  seed working portal: hull = the projection's hull, nearest z 0, cluster = initial
  also seed (copies of the seed) every seam-connected cluster of initial (A.5) and every audio-cluster
       neighbour of initial with do_not_traverse = true
  queue (ring of 256) ← seeds
  while queue not empty:
    w = dequeue; skip if w.do_not_traverse
    for each portal index of w.cluster:
      skip if portal.flags has no-way (bit 3)
      skip if the far cluster is an audio cluster and this cluster is not (unless visibility_debug_audio_clusters)
      t = transform_portal(portal)        -- cached per portal per frame
      above = (portal.front cluster == w.cluster)
      pass if  (t.facing below      and !above and !one-way(bit 1))
            or (t.facing above      and  above and !one-way-reversed(bit 4))
            or (t.facing degenerate and (neither one-way bit, or one-way and above, or reversed and !above))
      and rect(w.hull) overlaps rect(t.hull)
      and the portal is not already on w's parent chain
      and the portal is active (doors, A.3.5)
      then new hull = convex_hull2d_intersect(w.hull, t.hull, ε 1e-4)
           (if the intersection routine fails it returns w's hull unchanged);
           keep only if ≥ 3 points: new working portal → far cluster; enqueue;
           also copy it to every seam-connected cluster of the far cluster (enqueued, traversable)
           and to every audio-cluster neighbour not already on the chain (do_not_traverse)
  merge per cluster: for working portals A, B of one cluster, if area(rect(A ∪ B)) < 1.5 × (area A + area B),
     A is killed into B (B takes the union rectangle and min nearest z)
  region: per cluster, one volume per surviving working portal = visibility_volume_build(projection,
     rect(hull)); volume keeps the portal's plane index
sort region clusters (cluster_remap_table)
```

`transform_portal` `[read M:0x14082C7F0]`: vertices → camera basis; clip against the plane z = 0 (keep z < 0,
ε 1/128); facing from the signed distance of the camera to the portal's collision plane: |d| > 1/64 → `below`
(d < 0) or `above` (d ≥ 0) when ≥ 3 clipped points, `degenerate` when 1–2, `none` when 0; |d| ≤ 1/64 →
`degenerate` if the camera's projection onto the plane is inside the polygon or any point survived. Points are
projected `(x, y) × −1/z`; `below` portals have their point order reversed. A degenerate portal that contains the
camera takes the whole frustum (nearest z ≤ 1/64); another degenerate portal takes its bounds grown by 1/256.
A portal whose nearest z exceeds the far distance is dropped.

Limits: 256 working portals, 5,120 hull points, 128 points a hull, 1,024 portals per BSP (cache), 64 seam links
a cluster, 128 region clusters, 512 volumes, 6 projections. Overflows log *"environment:portals:overflowed …"*
and truncate. `h100` zone sets hold up to 219 clusters (112 + 93 + 14), so a wide view can hit the 128-cluster
cap `[inferred from the counts]`.

**Volumes** (`visibility_volume_build`, Ares :51): six world planes from the 2D rectangle (left, right, bottom,
top through the eye; near = negated camera near plane; far at `z_far`), five world vertices, world bounds. The
clipped polygon is used only for traversal; **a cluster's visible region is the union of rectangular frusta**.

#### A.3.4 PVS shape (debug only) `[read M:0x14082D9E0]`

`structure_bsp_compute_cluster_active_pvs(initial)` `[read M:0x140506270]` (= Ares): the cluster's row from
`cluster pvs`; if the cluster is flagged `pvs affected by door portal`, start from the `doors closed` row and
add, iteratively, the closed rows of both sides of every active door portal reached. Each set bit → a region
cluster with one full-frustum volume.

#### A.3.5 Doors

`portal_activation_door_portal_search_for_doors` `[read M:0x14050FED0]` and the machine updates
`0x140B71BC0`, `0x140B722D0`, `0x140B728E0` (callers of `portal_activation_set_portal_active`): a machine listed in
the active zone set's `portal=>device mapping[bsp]/device portal associations` (matched by `device id`) owns
`game portal count` portals from `first game portal index` (mapped through `game portal to portal map`). Per Ares
`machine_update_occlusion` (`devices/device_machines.cpp:342`) a door portal is active while the machine can move
toward a non-zero position or its position ≠ 0; a deleted machine reopens its portals `[read A]`; ODST call sites
exist, bodies not diffed. **A door at rest at position 0 closes its portals and blocks the view.**

#### A.3.6 Other views

Light, lightmap-shadow and cinematic-shadow collections use the same compute with their own projections or a
sphere (radius < 3 → sphere flood) `[read M:0x14065A810]`. Each player view computes its own camera collection.

### A.4 What the result gates

| Item | Rule | Source |
|---|---|---|
| Cluster | Listed if its `mesh index` is valid; bit set in `visible_cluster_bitvector` | `[read M:0x140831E50]` = Ares :124 |
| Cluster parts | Per-mesh MOPP (`render geometry/per mesh mopp[mesh]`, second code after the first's size) queried with each volume's six planes; subpart hits → part bits. No MOPP or no subparts → the cluster's parts are **not** marked visible. PVS shape → all parts. | `[read M:0x140832AC0]` = Ares :325. Kit: `h100_000` has 343 `per mesh mopp` for 343 meshes `[tag]` |
| Instances | Through the visible cluster's mesh `instance buckets`; listed once a frame; `world bounding sphere` against the cluster's volumes (or always, with `use pvs`); fade alpha > 0; radius ≤ 6 → fully visible, else all parts | `[read M:0x140831E50, 0x140833210]` |
| Objects | Per visible cluster: collideable and non-collideable cluster partitions; payload not flagged invisible; sphere against that cluster's volumes. Membership (Ares `objects.cpp:8440`, `cluster_partition_reconnect`): `structure_clusters_in_sphere(location cluster, attached bounds centre, radius)` — flood from the object's own cluster (and its seam twins) through every portal the bounding sphere touches; cinematic-visibility objects: all clusters | `[read M:0x140830A20, 0x1406380F0]`; reconnect `[read A]` |
| Portal-sphere test | `[read M:0x140637620]`: d = signed distance to the portal plane; reject if |d| ≥ r or the sphere misses the portal's bounding sphere (`(r + radius)² ≤ |centroid − c|²`); else project the centre onto the plane and drop the dominant axis (normal component > 0: x→(y,z), y→(z,x), z→(x,y); ≤ 0: swapped), and accept unless the centre lies outside some polygon edge by more than `sqrt(r² − d²)` (`0x140740020`) | closes 1-h3 D.9.4's first helper for ODST |
| Sky | Sky objects (object source 4) found in a visible cluster are appended to the frame's sky list, not drawn as objects; only `skies[0]` draws. A sky object's clusters = those whose `attached sky indices` equals its index | `[read M:0x140830A20]`; membership `[read A]` |
| Lights | Camera collections only: each visible cluster's light partition; sphere against the volumes (or `use pvs`) | `[read M:0x140830A20]` |
| Decals | A decal system is submitted if any of its four cluster refs is visible | `[read A]` (1-h3 E.1); ODST not re-read |
| Decorators | Per visible cluster's `decorator groups` | 2-h3 §5 (Halo 3 MCC), 2-odst §6; not re-read |
| Effects, weather | Weather is created by game-PVS change, not by camera visibility (C.4); particle visibility not read | — |

The game's *active* clusters (object activation, decal streaming, weather) are a separate thing:
`game_compute_pvs` `[read M:0x14038C6B0]` ORs players' PVS rows; in the editor, UI shell or
`debug_pvs_editor_mode` it uses the PVS row of the first output user's camera cluster.

### A.5 Several BSPs

* Every BSP in the zone set's `bsp zone flags` is active; traversal is per cluster reference `{bsp, cluster}` and
  crosses BSPs **only through seams**: when a working portal reaches a cluster, copies go to every cluster
  `structure_seams_connected_cluster_references_get` returns `[read M:0x140509090]` — for each seam index of the
  cluster, the matched cluster of the other BSP on that seam; if this cluster's entry has no partner, every
  partnerless entry of the other side is returned. ODST stores 64 links (Ares 32) and 20-byte cluster entries
  (Ares 16).
* The hub's set is chosen by scripts: `h100_cinematic_zone_set` / `h100_gameplay_zone_set` switch by the scene
  the player returns from (`set_050`, `set_090`, `set_040`, `set_oni`, `set_030`, `set_000`); trigger volumes named
  `zone_set:<name>:*` / `begin_zone_set:<name>:*` switch as the player walks `[tag]` (`h100_progression`,
  `h100_mission` sources). `h100` zone sets are all district + `h100_shared` (mask bit 8), except `set_shaft`
  (BSP 10 alone) `[tag]`.
* Load: `game_options.initial_zone_set_index` (validated < 48 `[read M:0x140390740]`), pinned to the scenario's
  range at game start `[read A:main/main_game.cpp:1692]`; campaign launches take it from the insertion point.
* Scenario load postprocess `[read M:0x1404EA6D0]` edits the list first: masks trimmed to the BSP count and to
  resolvable BSPs; in campaign, zone sets flagged debug (`0x2`), named `all` (string id 458), or with every BSP
  set and the word `all` in the name are **removed**, as are zone sets left with no BSP and previously
  generated ones (`0x4`); none left → one zone set per BSP, named after it.

### A.6 What the previewer's engine must provide

| Query | Reads | Notes |
|---|---|---|
| `leaf_from_point(bsp, p)` | collision BSP nodes + planes, both layouts (A.2) | needed by four other builders too (digest §5) |
| `cluster_from_point(p)` with stored-cluster fallback | sbsp `leaves[]/cluster`; active BSP mask | A.2 |
| `transform_portal`, 2D convex-hull intersect, rectangle merge | `cluster portals` vertices, collision planes | A.3.3 constants |
| Portal traversal → `{cluster → [rect volumes]}` | `clusters/portals`, portal flags, audio bitvector + neighbours, active-portal bits | caps 128 clusters / 512 volumes; keep them or log |
| Seam links | sbsp `seam identifiers[]/cluster mapping`, cluster `seam indices` | build once per zone set (A.1.2) |
| Door state | `portal=>device mapping`, machine initial positions | or treat all portals open (Sapien behaviour unknown) |
| Sphere/box vs region volumes | volumes | instances, objects, lights |
| Part culling | per-mesh MOPP, or a substitute | a part-bounds test against the volumes is a conservative substitute `[inferred]` |
| `structure_clusters_in_sphere` + portal-sphere test | portals, planes, seams | object and light membership, atmosphere blending (1-h3 D) |

---

## Part B — What Sapien shows

ODST has no Sapien database. `halo3odst_mcc_sapien.exe` / `_play.exe` exist beside the kit, with a stray unpacked
`halo3odst_mcc_sapien_play.exe.id0/.id1/.id2/.nam/.til` set dated 13:29 today (not this agent's; left untouched).
What follows comes from the branches the editor shares with the game code: in `atlas_tag_test` the
`game_in_editor` call sites call `0x14014BE10`, whose body is folded to `xor al, al; ret` (132 call sites share
it, so it was not renamed).

### B.1 Zone set on opening

| Fact | Source |
|---|---|
| The editor names the map (`editor_get_map_name`) and launches it like a game | `[read A:main/main_game.cpp:418]` |
| Start zone set = `initial_zone_set_index` (0 for a plain launch), pinned to range, after the postprocess of A.5 | A.5 |
| Zone-set switches in the editor go through `editor_switch_zone_set` (editor code) | `[read A:main/main.cpp:2922]` |
| Map reset in the editor keeps the current zone set | `[read A:main/main_game.cpp:430]` |
| **Cannot be established here:** whether Sapien opens on zone set 0, a remembered one, or all BSPs | needs the Sapien binary |

For `h100`, zone set 0 is `set_l100` = `h100_050` + `h100_shared` `[tag]`.

### B.2 Placements: editor against game

| Rule | Editor | Game | Source |
|---|---|---|---|
| Global walk, 15 types | `!not automatically && startup && (editor \|\| !pvs bound)` | same without the editor term | `[read M:0x140AF9C90]` (bit 0 not automatically, bit 7 pvs bound, bit 8 startup in memory) |
| PVS-bound placements | created by the walkers | created/destroyed by cluster activation | `objects_activation` returns at once in the editor `[read M:0x140AC9FA0]` |
| PVS-bound objects deleted on deactivation | no | yes | `[read A:objects.cpp:7899]` |
| `only visible in editor` definitions | shown | hidden (outside Forge) | `[read A:objects.cpp:2172]` |
| Multiplayer properties of vehicles, weapons, equipment, scenery, crates | read | read only in multiplayer | `[read A:object_placement.cpp:516]` |
| Startup and other scripts | **not run** (`g_run_game_scripts = false`) | run | `[read M:0x14044ABD0]` |
| Decorators | drawn straight from scenario placements | baked per BSP on activation | 2-odst §6; `[read T:0x14099CAB0]` skips the bake under the same stub |
| `not automatically` placements, AI squads, script-created objects | **not created by the shared code**; whether Sapien's own code creates them cannot be read here | not created (squads only via `ai_place`) | — |

### B.3 The hub

`h100` has 3,934 placements; **266 are automatic** (170 machines, 29 arg devices, 18 vehicles, 15 crates,
13 sound scenery, 10 controls, 7 scenery, 4 bipeds) `[tag]`. In the game, `h100_startup` → `start` →
`h100_mission` / `l100_mission` / `h100_mainmenu` → `initialize_h100` (sources `h100_mission.hsc`,
`h100_progression.hsc` `[tag]`):

1. switch to the cinematic zone set for the scene returned from, then the gameplay zone set;
2. `h100_loaded_bsps` watches `current_zone_set_fully_active` and maps zone set → active district booleans;
3. `h100_object_management` destroys the folders of inactive districts and calls `h100_<bsp>_create` for each
   active one, then `h100_close_security_doors` sets 15 security doors to position 0.

`h100_<bsp>_create` creates **editor folders** with `object_create_folder_anew` (folder = placement
`object data/editor folder` → scenario `editor folders[]`); counts below are placements whose folder is in the
list `[tag]` (script `hub.py` over the scenario):

| District | Folders | Placements in them | Notes |
|---|---|---|---|
| 000 | 9 | 346 | `arg_machines_sc150_04/05`, `dm_`, `fx_`, `bp_`, `wp_`, `eq_`, `sc_`, `cr_bsp_000` |
| 030 | 13 | 437 | |
| 040 | 12 | 556 | |
| 050 | 14 | 63 always + 212 (normal) or 350 (from the main menu) | + `object_create_anew` of 3 named objects |
| 060 | 11 | 530 | |
| 080 | 14 | 594 | |
| 090 | 9 | 231 | |
| 100 | 9 | 94 | |
| oni | 6 | 26 | |
| shared, shaft | — | 0 | no create script |

Folder prefixes: `sc` scenery, `cr` crates, `dm` device machines, `fx` effect scenery, `bp` bipeds, `wp` weapons,
`eq` equipment, `arg_machines_*` ARG devices. Other scripts create the rest (terminals, `l150`, survival, ARG). A
still view of, say, `set_050` that matches the game's steady state = the automatic placements whose
`can attach to bsp flags` meet BSPs 3 and 8, plus folders of district 050 (normal branch), with the 15 security
doors at position 0. Doors closed at 0 also close their portals (A.3.5).

### B.4 Editor-only overlays (list)

`render_sapien` pass `[read A:main/main_render.cpp:427]`; `editor_should_render_object`,
`editor_should_render_transparent_geometry` `[read A:editor/editor_stubs.cpp, game/game_engine_display.cpp:364]`;
working-portal debug (`render_debug_working_portal_stack` `0x14082C290`: portal colours by flag — one-way,
door open/closed, no-way); `visibility_debug_portals`, `…_audio_clusters`, `debug_pvs`, `debug_pvs_render_all`,
`debug_pvs_activation`, `debug_pvs_editor_mode`, `debug_zone_set_critical_portals` (debug globals `[read M]`);
structure-seam debug (`0x14050A320`); trigger volumes, cutscene flags, camera points, comments, decorator brush.

---

## Part C — Thin evidence and features back in scope

### C.1 ODST items that rested on Ares or Halo 3

| # | Digest item | Verdict | Evidence |
|---|---|---|---|
| 1 | Runtime decals: "bake not found; place as stored" (2-odst §7, contradiction 6) | **Corrected.** The tag game builds sbsp `runtime decals` at BSP activation, slot 5 of the `c_decal_system` game-system table (`0x1410EEED8`): qsort scenario decals by cluster (*"sort_structure_bsp"*), test point `position + 0.1 × M.up`, cluster from the leaf, stored position = that point. Same as Halo 3. | `[read M:0x140647260, 0x14064EE70]`, `[read T:0x140B51280]` |
| 2 | Decorator packing (contradiction 5) | **Both reports right for their game.** ODST tool bake writes clamp 65,535, signed bytes `q × sqrt(clamp(scale, −2, 2)) × 127/√2`, rounded, tint × 255 through `0x140827940`, ground tint; no light raycast. The bake reads placement `runtime bsp index` (+73), `cluster index` (+74), `cluster decorator set index` (+76): stored, not computed. | `[read T:0x14099A740, 0x1409994D0]` |
| 3 | Tool-side cluster palettes, cubemap lists, decorator bake | **Confirmed present** in T: cluster data `0x14099CB50` (same sound-cluster message as Halo 3), cluster cubemaps `0x140B225C0` (*"exceeded the maximum number of cubemaps in a cluster"*), wrapper `0x14099CAB0`; the tag game has the same three (`0x1405069C0`, `0x140728680`, `0x140504580`). Bodies not diffed against Halo 3. | `[read T]`, `[read M]` |
| 4 | skya postprocess (β vectors) | **Confirmed present**: `c_atmosphere_fog_interface__precompute_scattering_coefficients` `T:0x140B54710` holds Halo 3's literals 248.05023 and 2.545e25. Not diffed. | `[read T]` |
| 5 | Scenario resource merge in the tool (2-odst §14.4) | **Confirmed present**: `T:0x14085F800` (*"about to be stomped over isn't empty"*, *"missing scenario resource"*), two entry points `0x14085F7E0` (flag 1) / `0x14085F7F0` (flag 0). Callers not traced. | `[read T]` |
| 6 | Weather from the camera cluster (digest row "flocks, weather") | **Refined**: built on game-PVS change for every active cluster, single view only; cluster `atmosphere index` (+25; −1 → palette entry 0) → sbsp `atmosphere palette` → skya setting → its `weather effect` (setting +152); one effect per setting. | `[read M:0x140654170]` |
| 7 | Zone sets "default: first, or all BSPs `[inferred]`" | **Replaced** by A.5 (postprocess) and B.1. | `[read M:0x1404EA6D0]` |
| 8 | Zone-set PVS: "guardian's is stale" style concerns | **ODST rebuilds a stale PVS at load** (A.1.3); the kit's are all valid. | `[read M:0x1404F8CC0]`, `[tag]` |
| 9 | "Visible clusters come from the visibility region (the region builder was not read)" (1-odst §4.10) | **Closed**: Part A. | — |
| 10 | Cluster per-vertex branch, two-set lightmap choice, object probes source, fade clamp (contradictions 1–3) | Not re-read this round. | — |

### C.2 `stipple` and externs by name

The pass-level `stipple` rule (stencil modes 21–23, `stipple_threshold = (alpha >> 3)/255`, entry 18, fade pass on
from view start to the end of static lighting) was already `[read]` in MCC (1-odst §4.2) and is not repeated.
Externs-by-name rests on the definitions (`render_method_extern_enum` renumbered) and was not re-read in code.
Not done this round: the `stipple` HLSL body and `dither_pattern2` against Halo 3's stencil pattern.

### C.3 VISR over a level

From 1-odst §5.1, with the two unresolved cases closed `[read M:0x14093D7D0]`:

* Class by ODST object type (table `0x141965398`): biped, vehicle, weapon, creature, giant → team colour (1);
  equipment, machine, control → 0; arg device, terminal → 3; projectile, scenery, sound scenery, crate,
  effect scenery → not drawn.
* **Scenery and crates** (type mask `0x880`) get class **3** when listed in scenario `scavenger hunt objects`
  (scenario +2032, 36-byte elements, valid index at +32) and the scavenger-hunt test `0x14014E0F0` passes
  (`0x140B3E550`).
* **Weapons** are drawn only when `0x140B13A70` is true: not when `0x140B16AB0` (held) is true; otherwise true when
  the weapon definition's first block entry has no positive count at +10 or the object's fields +558/+562 are
  non-zero, else `0x140B16740` decides. Not interpreted further.
* Structure and instances keep stencil 254 → class 4 ("everything else"); edges come from scene depth. Settings:
  scenario `vision mode override`, else `globals\default_vision_mode` `[tag]`.

### C.4 Flocks, weather, water

| Feature | ODST against Halo 3 |
|---|---|
| Flocks | Same (2-odst §9, `0x140D6B910` = Ares `ai_flocks.cpp:182`); `sc110` has 1, `h100` 0 `[tag]`. |
| Weather | C.1 row 6. |
| Water | Same stage and externs (1-odst §4.7); renderer bodies not re-read. |

### C.5 Digest §8 items closed in passing

* §8.1 (BSP leaf query): the rule is A.2, for both collision layouts.
* §8.4 (ODST tool unread): decal offset, decorator bake, resource merge — C.1.
* Fog phase "two unread portal helpers": `sphere_intersects_cluster_portal_internal` read (A.4);
  `structure_distance_to_portal` not.

---

## What stays open

| # | Question | Would settle it |
|---|---|---|
| 1 | Which zone set (or BSP set) Sapien opens on, whether Sapien creates `not automatically` placements and squads, and its door state | Analyse `halo3odst_mcc_sapien.exe` (a database does not exist; a stray unpacked set does) |
| 2 | Portal-flow PVS clipping inner loop `0x140742260` and the sky-weight flood `0x1404F4A30` | Needed only for tags with a stale PVS (none counted) or several skies; decompile both |
| 3 | Door portal rule in ODST bodies (`0x140B722D0` etc.) against Ares `machine_update_occlusion` | Decompile the three callers of `0x140510940` |
| 4 | A substitute for per-mesh MOPP part culling | Decide (part bounds test) or port the MOPP query |
| 5 | How `z_far` is chosen for the render camera (it bounds the traversal) | `render_camera_build` |
| 6 | Seam runtime entry layout (20 bytes) fields after the centre | Already enough for the rule; decompile `0x1405088B0` fully if needed |
| 7 | Decal/decorator gating by visible cluster in ODST (taken from Ares/Halo 3) | Decompile `c_decal_system::submit_all` and `render_decorators` loops |
| 8 | Whether the 128-cluster region cap is hit on the hub | Run the port on `h100` from a high viewpoint |

## Functions named this round

M (`atlas_tag_test.exe.i64`): those in A.0 plus `scenario_zone_set_pvs_*` (`0x1404F8CB0`, `0x1404F8CC0`,
`0x1404F3D70`, `0x1404F44B0`, `0x1404F7DB0`, `0x1404F5370`, `0x1404F63F0`, `0x1404F4E70`, `0x1402FA810`),
`scenario_structure_bsp_get` `0x1404EAE80`, `game_is_running_lightmap` `0x14038F450`, `hs_runtime_initialize`
`0x14044ABD0`, `structure_bsp_build_runtime_decals_from_scenario_mcc` `0x14064EE70`,
`runtime_decal_sort_by_cluster_proc` `0x14064AAB0`, `c_decal_system__initialize_for_new_structure_bsp_mcc`
`0x140647260`, `structure_bsp_build_decorators_from_scenario_mcc` `0x140504580`,
`structure_bsp_build_cubemaps_from_scenario_mcc` `0x140728680`,
`structure_bsp_build_cluster_data_from_scenario_mcc` `0x1405069C0`, `c_hud_camera_view__render` `0x14093D7D0`.

T (`halo3odst_mcc_tool.exe.i64`): `structure_bsp_build_runtime_decals_from_scenario_mcc` `0x140B51280`,
`runtime_decal_sort_by_cluster_proc` `0x140B4E100`, `structure_bsp_build_decorators_from_scenario_mcc`
`0x14099A740`, `structure_bsp_build_cubemaps_from_scenario_mcc` `0x140B225C0`,
`structure_bsp_build_decorators_and_cubemaps_from_scenario_mcc` `0x14099CAB0`,
`structure_bsp_build_cluster_data_from_scenario_mcc` `0x14099CB50`,
`c_atmosphere_fog_interface__precompute_scattering_coefficients` `0x140B54710`.

Scratch (decompiles, census scripts): `/private/tmp/claude-501/s/356252300144/scratchpad/r4-odst/`.
