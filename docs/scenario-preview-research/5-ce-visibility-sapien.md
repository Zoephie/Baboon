# Halo CE (MCC): visibility, what Sapien shows, and reopened items (round 4)

Research input, 2026-12-09. Builds on `4-ce-digest.md` and the reports it points into (`1-ce-level.md`, `2-ce-placed.md`, `3-ce-carryover.md`), which are not repeated here.

**Markers.** `[read M:addr]` = MCC `haloce_mcc_tag_test.exe` (the target), `[read X:addr]` = HCEX `HCEX_Release.xex` (Xbox 360; Bungie names and types), `[read S:addr]` = MCC `haloce_mcc_sapien.exe`, `[tag]` = counted in loose kit tags, `[inferred]` = reasoning, not read. Where MCC and HCEX differ, MCC wins and the difference is listed in A.6.

**Method.**
- All four databases were opened only through the bridge and were never undefined or redefined. Tag_test was saved with 33 new function names (listed in section E). HCEX, Sapien and tool got no names. The tool database was not opened this round.
- The kit counts come from a throwaway classic-tag reader driven by Baboon's `definitions/haloce_mcc/*.json`. Every one of the 96 sbsps parses to exactly its file size. It was then run over all 96 sbsps and all `.scenario` tags under `~/Halo/haloce_mcc/tags`.
- The collision ray walk was transcribed to Python and checked against kit BSPs (C.1).
- The scripts are in `/private/tmp/claude-501/s/356252300144/scratchpad/r4-ce/` (`cetag.py`, `census.py`, `pvsall.py`, `bsp.py`, `ray.py`, `raytest.py`, `dead.py`, `nosub.py`). A reboot can clear that folder.

---

## Short answers

| Question | Answer | Where |
|---|---|---|
| What does visibility read? | Per cluster: `subclusters`, `portals`, `mirrors`, `sky`, lens flare marker range. Plus `cluster portals`, `cluster data` (the PVS), `leaves[].cluster`, `collision bsp[0]` (camera leaf, portal planes), `world bounds`. Everything is **populated in loose tags**: nothing needs building | A.1 |
| PVS format | `cluster data` = one bit row per cluster, `(count+31)>>5` 32-bit words, **little-endian words inside the big-endian tag**. Over all 96 sbsps every row has its own bit set, the matrix is symmetric, and every portal's two clusters see each other | A.1 |
| Portal plane side | `plane index` points into `collision bsp[0].planes`. The normal points **into the back cluster** (checked by leaf lookup in 3 sbsps) | A.1 |
| Camera position | `bsp3d_test_point(collision bsp[0], node 0, eye)` → leaf → `leaves[leaf].cluster`. If the eye is in no leaf, the **last valid leaf is kept**. Before any valid leaf, cluster = −1 | A.2 |
| Camera in no cluster | MCC, the game and Sapien all behave the same: **no structure and no objects are drawn** (no rendered clusters), while particles in any cluster pass. Sapien keeps the last leaf too. On a BSP switch it teleports the camera 2.5 units behind `cluster portals[0].centroid` if the eye is outside | A.2, B.1 |
| Per-frame build | Depth-first portal walk from the camera cluster. A portal is entered only when it is in the camera cluster's PVS, the eye is on the near side by more than 0.1, and its projected polygon intersects the current 2D region. Each reached cluster gets the bounding rectangle of all regions that reached it, then a sub-frustum. Subclusters are AABB-tested against that sub-frustum and add their surfaces | A.3 |
| What it gates | Structure surfaces (via subclusters), objects, lights, lens flare markers, decals (per rendered cluster), particles (cluster bit) and particle systems (PVS). **Not** gated: detail objects, weather, sky selection (camera cluster only) | A.4 |
| Sapien's default BSP | `structure bsps[0]` on open, one at a time, switched from a dialog. Never more than one | B.1 |
| Sapien placements | Every placement with a valid palette entry, whatever its flags, through the same per-type `place` procs (so `dead` works). **No AI** at load (`ai_place` is skipped in the editor). **Level scripts do not run** (`run_game_scripts` starts at 0) | B.2 |
| Dead units | Pose = frame `frame_count − 4` of unit-damage slot **121** (`s-kill`, `back`, `gut`), resolved through the animation's permutation chain with the RNG. The same in MCC game, HCEX and Sapien. Kit: 331 of 332 dead placements resolve | B.3 |
| Sapien render defaults | Every `rasterizer_*`, `weather`, `decals` and `render_shadows` default matches the game. Its world passes are the game's | B.4 |
| Collision ray test | Fully transcribed (C.1). The Python port agrees with the engine's own invariants on 1,860 kit hits | C.1 |
| HCEX-only rules | `unit_place`, `encounter_create`, `device_add_scenario_information`: **same in MCC**. The one addition is a debug "force encounter" index in MCC's creation loop | C.2 |

---

## A. Visibility

### A.1 Data

Offsets are inside the sbsp tag (`scenario_structure_bsp`, 648-byte root) and its blocks. Names are the kit definition's.

| Data | Fields read | Reader | Loose tags |
|---|---|---|---|
| `clusters` (+308, 104 bytes) | `sky` +0, `subclusters` +52 (36 bytes: `world bounds x/y/z` +0..+23, `surface indices` +24 of 4-byte surface indices), `first lens flare marker index` +64, `lens flare marker count` +66, `surface indices` +68, `mirrors` +80, `portals` +92 (shorts → `cluster portals`) | `structure_visibility_*` `[read M:0x895BA0, 0x896530; X:0x837C5F08, 0x837C57D8]` | Populated. The cluster-level `surface indices` (+68) are **empty in all 96 sbsps**: they feed a legacy path (below) |
| `cluster portals` (+340, 64 bytes) | `front cluster` +0, `back cluster` +2, `plane index` +4 (into `collision bsp[0].planes`), `centroid` +8, `bounding radius` +20, `vertices` +52 (12-byte points). `flags` (`ai can't hear through this`) is not read by visibility | `portal_hull_from_points` `[read M:0x894F10]`, `sphere_intersects_cluster_portal` `[read M:0x896F50]` | Populated |
| `cluster data` (+320, data) | `cluster_count × ((cluster_count+31)>>5)` 32-bit words; bit *j* of row *i* = cluster *j* potentially visible from *i* | `structure_bsp_get_cluster_pvs` `[read M:0x8915D0]` (asserts the size) | Populated. **Words are little-endian** in the big-endian tag file (read as big-endian, only 12 of 33 a10a rows see themselves). Read little-endian, all 96 sbsps pass three checks: every row has its own bit set, the matrix is symmetric, and every portal's two clusters see each other `[tag]` |
| `leaves` (+224, 16 bytes) | byte rectangle +0 (6 bytes, used by `build_surfaces`), `cluster` +8, `surface reference count` +10, `surface references` +12 | `structure_visibility_find_camera` `[read M:0x896040]` | Populated |
| `collision bsp[0]` (+176) | `bsp3d nodes` +0 (12 bytes: plane, back, front), `planes` +12 (16 bytes) | camera leaf, portal planes | Populated. `nodes` (+188, render nodes) has the same count as the collision nodes in all 96 sbsps `[tag]` |
| `mirrors` (per cluster, 64 bytes) | `plane` +0, `shader` +36 (index +48), `vertices` +52 | `structure_visibility_find_mirror` `[read M:0x896110]` | 19 mirrors in 5 sbsps (3-ce D.5.5) |
| `sound PAS data` (+532) | Same layout as the PVS (audible set) | Sound only, not visibility | Populated |
| `leaf map leaves` (+624), `leaf map portals` (+636) | Leaf-level portals | Only debug draws were found: `structure_render_preprocess` `[read M:0x8940F0]`, gated by `debug_leaf_index`, `debug_leaf_portal_index`, `debug_leaf_portals`. Readers were not searched exhaustively | `leaf map leaves` empty in all 96; `leaf map portals` non-empty in 40 |

Kit counts for the two required levels `[tag]`:

| sbsp | clusters | subclusters | subcluster surface indices | cluster portals | portal vertices | portal index entries | PVS bytes | PAS bytes | leaves | leaf surfaces | surfaces | mirrors |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| `levels\a10\a10a` | 33 | 675 | 40,959 | 34 | 338 | 68 | 264 | 528 | 6,216 | 60,317 | 40,946 | 0 |
| `levels\test\bloodgulch\bloodgulch` | 30 | 183 | 6,324 | 74 | 727 | 148 | 120 | 435 | 5,971 | 14,150 | 5,503 | 0 |

The full 96-sbsp table is `census.txt` in the scratch folder.

- Clusters with no subclusters: 30 in 6 sbsps. All of them own no surfaces, so nothing is lost.
- 7 surfaces in `swampthing` and 5 in `d20_start` are in **no subcluster**. The game never draws them `[tag]` (`nosub.py`).

**Portal plane orientation.** For each portal the test point `centroid ± 0.25 × normal` was looked up through the leaf BSP `[tag]`:

| sbsp | `+n` lands in the back cluster | `−n` lands in the front cluster | Lands elsewhere (thin clusters) |
|---|---|---|---|
| a10a | 34 of 34 | 30 of 34 | 4 |
| bloodgulch | 74 of 74 | 74 of 74 | 0 |
| b30a | 191 of 196 | 186 of 196 | the rest |

So the normal points from front to back.

**Who builds what.** Nothing visibility needs is missing from loose tags. The tools bake it all (the 1-ce §12 list is confirmed: subclusters, PVS, portals and mirrors are present).

### A.2 Where the camera is

`[read M:0x896040 find_camera; S:0x504B40 inlined]` and HCEX `0x837C4680`, all identical:

```
leaf = bsp3d_test_point(collision_bsp[0], node 0, eye)        // M:0x814480: child = dot(n,p)-d >= 0 ? front : back
if leaf == -1:
    leaf = last_leaf if last_leaf < leaves.count else -1        // last_leaf persists across frames
last_leaf = leaf
cluster = (leaf == -1) ? -1 : leaves[leaf].cluster
visible_sky_index = (cluster == -1) ? -1 : clusters[cluster].sky
visible_sky_model = sky(visible_sky_index) exists and has a model
```

| Case | Game (MCC) | Sapien |
|---|---|---|
| Eye leaves the BSP | Keeps the last leaf and cluster. Portals are then tested from the real eye position, so only portals facing it open | Same `[read S:0x504B40]` |
| Never inside (start value) | `cluster = −1` | `last_leaf` starts at **−1** (`.data` 0xFFFFFFFF at S:0x4DEF654), so `cluster = −1` |
| `cluster = −1` effects | `visible_cluster_flags` all set, but **no rendered clusters**. So no structure surfaces, objects, lights, lens flares or decals. Particles pass (they test the flags). Sky model off; fog uses the indoor block of `skies[0]` (1-ce §5) | Same code `[read S:0x66E3F0, 0x66FC20]`. Sapien moves the camera into the BSP when switching BSP or restoring a camera point: 2.5 units back along the view from `cluster portals[0].centroid` `[read S:0x478A40, 0x44F310, 0x546560]` |

- `render_player_frame` also computes "eye outside the BSP" (open question 13 of 1-ce) and stores it at window parameter +6. **Its only reader is `render_debug_structure_collision_when_outside`** `[read M:0x82EB29 xref]`. When the debug global `debug_structure` is on, or `debug_structure_automatic` is on and the eye is outside, that function draws the collision edges, the world bounds and the invisible collision surfaces.
- Sapien sets `debug_structure_automatic = 1` only in `SAPIEN_NO_RENDER` mode `[read S:0x43C687, 0x43C013]`. So the overlay is off by default. **Item 13 is closed.**

### A.3 The per-frame build

`structure_visibility_compute` `[read M:0x895BA0; X:0x837C5F08; S:0x66E3F0]`:

1. Clear `visible_cluster_flags` (to all ones when `cluster == −1`, else zeros), `environment_surface_flags` and `rendered_cluster_count`.
2. **Portal walk** (only when `cluster != −1`).
   - Start region R0 = the frustum's projection rectangle as a 4-vertex polygon in *tangent space* (`x/−z, y/−z` of view space). That rectangle is `render_frustum_get_projection_bounds` `[read M:0x82A9D0]`: `((−p89 ∓ 1)·(−1/p81), (−p90 ∓ 1)·(−1/p86))` from the projection terms.
   - Then call `traverse_cluster(camera_cluster, R0)` `[read M:0x896530; X:0x837C57D8]`:

```
traverse_cluster(c, R):
    visited[c] = 1                                  // stack-local "on the current path" bit
    rc = rendered entry of c, created on first visit (max 128, MAXIMUM_CLUSTERS_PER_STRUCTURE 512)
    rc.clip_rect = union(rc.clip_rect, bbox(R));  visible_cluster_flags[c] = 1
    for p in clusters[c].portals:
        P = cluster_portals[p];  o = (P.front == c) ? P.back : P.front
        if o out of range, visited[o], or !PVS[camera_cluster][o]: continue   // PVS row of the CAMERA cluster
        s = (P.front != c) ? +1 : -1                 // side multiplier
        r, H = portal_hull(eye, plane(P.plane index), P.vertices, s)
        if r == 2: traverse_cluster(o, R); continue  // eye within 0.1 of the portal plane: pass R unchanged
        if r == 1: continue                          // eye behind the portal, or hull degenerate
        if !visible_sky_model and every vertex v has dot(v - eye, forward) > z_far: continue
        Q = convex_hull2d_intersect(R, H, tol)       // tol 0.0003 MCC, 0.0001 HCEX
        if |Q| > 0: traverse_cluster(o, Q)
        elif |Q| == -1: log "portal intersection failed." (MCC); traverse_cluster(o, R)
    visited[c] = 0                                   // so a cluster can be reached again by another path
```

`portal_hull_from_points` `[read M:0x894F10; X:0x837C4EE8]`:
- `dist = (dot(n, eye) − d) × s`. If `|dist| < 0.1` return 2; if `dist ≤ 0` return 1.
- Transform the vertices to view space and clip against the screen (near) plane with `convex_polygon3d_clip_to_plane` (tolerance 0.0001, ≤ 256 vertices).
- Project to `(x·(−1/z), y·(−1/z))`. The order is kept when `s × (camera.mirrored ? −1 : 1) == 1`, reversed otherwise.
- Return 1 if fewer than 3 vertices are left.

`convex_hull2d_intersect` `[read M:0x7ACD60]` is Sutherland–Hodgman: it clips Q by every edge line of P (edge normal `(y[i−1]−y[i], x[i]−x[i−1])`, normalised; degenerate edges are skipped). It returns −1 when the buffer overflows (512).

3. For every rendered cluster: `render_camera_build_clipped_frustum_bounds(camera, clip_rect)` `[read M:0x827B20]`.
   - This scales the rectangle by `aspect / tan(fov/2)` horizontally and `1 / tan(fov/2)` vertically into NDC-like bounds.
   - An empty or degenerate rectangle becomes the full `[−1, 1]²`.
   - Then `render_camera_build_frustum(camera, bounds, &rc.frustum, 1)`: four side planes, near and far, a world AABB of the frustum corners, and (MCC only) a projection.
4. `structures_use_pvs_for_vs` (debug, default 0): the rendered set is the whole PVS row, each with the full frustum.
5. **Surfaces.** If `clusters[0].subclusters.count != 0` (true in every kit sbsp that has surfaces), every subcluster of every rendered cluster is tested with `render_frustum_cube_visible(rc.frustum, subcluster.bounds)` `[read M:0x82A660]`. On a pass, all its `surface indices` are set in `environment_surface_flags`.
   - The cube test: reject on the frustum's world AABB, then test the 8 corners against the 4 side planes. The box is rejected only when all corners are outside one plane. No near or far plane is used; distance is limited only through the AABB.
   - MCC uses `rc.frustum` unless `cluster == −1` or the PVS debug flag is on (then the full frustum).
   - The fallback path, when cluster 0 has no subclusters, is `traverse_surface_lists` `[read M:0x896B60]`. It reads `clusters[].surface indices` as runs of `{lightmap, material, count, surfaces…}` with a per-triangle frustum test, and logs "this structure_bsp needs to be reimported". No kit sbsp with surfaces takes it.
6. `structure_render_preprocess` `[read M:0x8940F0 → 0x8938B0]` turns the flags (ascending surface index) into the frame's single dynamic triangle list. Every structure pass uses that list (1-ce §2).

**Limits.**

| Limit | MCC | HCEX |
|---|---|---|
| Rendered clusters | 128 (assert) | — |
| Clusters per structure | 512 (visited and index arrays) | — |
| Hull vertices | 256 | 256 |
| Recursion depth | No other limit | — |
| Environment surfaces | **No cap** in the subcluster loop | Stops at 0x4000 (16,384) |

**Mirrors.**
- `find_mirror` runs before the main view `[read M:0x896110]`. It goes over every cluster in the camera cluster's PVS and every mirror in it. It uses `portal_hull_from_points` with `s = +1`, so the eye must be on the side the mirror plane faces, or within 0.1 of it. The hull is then intersected with the screen rectangle (tolerance 0.0001).
- The mirrored view then runs the whole `structure_visibility_compute` again inside `render_window`. It starts from **the mirror's cluster**, with the mirrored camera and frustum. Portal sides are tested from the mirrored eye, and hull winding flips because `camera.mirrored` is set.
- `find_camera` is not rerun, so sky, fog and weather stay the real camera's `[read M:0x826C30; S:0x504B40]`.
- The rest of the mirror path is in 3-ce D.5 (see C.3).

**Fog screen** does not rerun visibility: its two structure redraws use the frame's triangle list `[read S:0x505690 "structure_render_fog_screen0/1"; M: 1-ce]`.

### A.4 What the result gates

| Consumer | Rule | Ref |
|---|---|---|
| Structure (all passes, all materials) | The visible surface set from A.3 | `[read M:0x8940F0]` |
| Objects | `structure_visibility_find_objects` `[read M:0x896430; X:0x837C4DA8]`: for each rendered cluster, for each object in that cluster's partition (collideable first, then non-collideable), unmarked objects whose **render bounding sphere** passes `render_frustum_sphere_visible(rc.frustum)` (or any object when `cluster == −1`, which never happens since there are no rendered clusters). Cap 512 MCC, 256 HCEX | `[read M:0x830B60]` |
| Object cluster membership | `object_reconnect_to_map` `[read M:0x8059F0; X:0x836F08D8]`: location from the bounding-sphere centre (MCC object +92), else the origin (+24). If neither is in a leaf, the object is flagged "outside map" (0x200000), joins **no cluster and is never drawn**. Otherwise `cluster_partition_reconnect` → `structure_clusters_in_sphere(location cluster, centre, radius)`: flood through portals that `sphere_intersects_cluster_portal` (plane distance < r, centroid within `bounding radius + r`, then a 2D circle-against-polygon test of radius `sqrt(r² − dist²)` in the plane's dominant projection), at most 64 clusters ("spanned %d clusters"). Objects with a parent are not in partitions; they draw with the parent | `[read M:0x88DE30, 0x897570, 0x8976B0, 0x896F50]` |
| Lights | The same `find_objects` with the light partition and light bounding spheres, cap 128. Their cluster sets come from the same sphere flood | `[read M:0x7FB590; X:0x836F94E8]` |
| Lens flares (structure) | Every marker in `[first, first+count)` of every rendered cluster is submitted. No frustum test here; the occlusion query decides | `[read M:0x7FB590; X:0x83792628]` |
| Decals | `rasterizer_decals_draw(cluster)` per rendered cluster per layer, walking `decal_get_first_decal_index(cluster, layer)` | `[read M:0x827110; X:0x83711270]` |
| Particles | Drawn when the particle's cluster (datum +44) has its bit in `visible_cluster_flags` | `[read M:0x830DE0; X:0x837EB3C0]` |
| Particle systems | `scenario_location_potentially_visible_local(system location)`, a PVS test | `[read M:0x52B710; X:0x8373BC98]` |
| Detail objects | **Not gated**: the cells within ±1 of the camera's 8-unit cell (27 cells), only with exactly one local player | `[read X:0x83711A30; M:0x891C10]` |
| Weather | **Not gated**: the camera's leaf and cluster pick the palette entry (3-ce D.1) | `[read X:0x8373D838]` |
| Sky | Only the camera cluster's `sky`; drawn when it has a model | A.2 |
| Mirror | A.3 | |

### A.5 Culls layered on top

Already on record:
- Portal distance cull against `z_far` when no sky model is visible (A.3).
- `z_far` clamped to fog (1-ce §5.3).
- Object LOD forced to the top level and the 512 cap (2-ce §9).
- Detail-object cell window and fade (2-ce §4.3).
- Weather boxes (3-ce D.1.11).

No new gaps were found.

### A.6 MCC against HCEX

| Item | MCC | HCEX |
|---|---|---|
| Hull intersection tolerance in the portal walk | 0.0003 | 0.0001 (both use 0.0001 for mirrors) |
| Failed intersection | Logs "portal intersection failed." and recurses with the unclipped region | Recurses silently |
| Surface cap in the subcluster loop | None | 0x4000 |
| Rendered-cluster frustum | Built with a projection (last argument 1) | Without (0). No culling difference `[inferred]` |
| Rendered objects cap | 512 | 256 |
| Debug portal drawing | Added inside `traverse_cluster` (`debug_portals`) | — |
| Leaf walk and ray walk | Same (C.1) | Same |

### A.7 What the previewer's engine must provide

| Query | Inputs (layouts) | Output |
|---|---|---|
| `leaf_of(p)` | `collision bsp[0].bsp3d nodes` (12 bytes: plane, back, front), `planes` (16 bytes); `child < 0` ends; −1 = outside | leaf, `leaves[leaf].cluster` (+8) |
| `pvs(a, b)` | `cluster data`, row `a × ((n+31)>>5)` LE words | bool |
| `portal_hull(eye, view, P, s, mirrored)` | `cluster portals` (front/back, plane index → collision planes, vertices) | {0: polygon in tangent space, 1: reject, 2: pass through} |
| `clip_polygon_to_near` | View-space polygon, screen plane, tolerance 1e-4 | polygon |
| `hull2d_intersect(R, H, tol)` | Two convex polygons, ≤ 256 vertices | polygon / empty / failure |
| `subfrustum(camera, rect)` | Camera fov, aspect, rectangle | 4 side planes + near/far + world AABB |
| `cube_visible(frustum, aabb)` | Subcluster bounds (6 floats) | bool |
| `sphere_visible(frustum, c, r)` | Object or light render sphere | bool |
| `clusters_in_sphere(cluster, c, r)` | Cluster portal lists, portal plane, centroid, radius, vertices | ≤ 64 clusters |
| `ray(p, v, flags)` | C.1 | surface, plane, t, leaves |

---

## B. What Sapien shows

### B.1 BSPs

| Point | Reading | Ref |
|---|---|---|
| On open | Scenario load calls `load_structure_bsp(0)` after checking `structure bsps.count > 0` ("scenario doesn't have a structure bsp") | `[read S:0x4B33A0]` |
| Switching | Menu dialog: it may ask to save the current BSP; it can carry up to four block selections across; it calls `load_structure_bsp(i)` and logs "switched bsp to %s". If the camera is outside the new BSP, it teleports to `cluster portals[0]` | `[read S:0x478A40]` |
| More than one at once | No: one global BSP, as in the game. Visibility, the triangle list and placement creation all read the single global BSP | `[read S:0x66E3F0, 0x504B40]` |
| BSP-switch volumes | Not consulted for display `[inferred]`: the BSP changes only from the dialog or `switch_bsp` | |

So "as Sapien shows it" = `structure bsps[0]`, a user choice to change it, and only that BSP visible.

### B.2 Placements

**Creation path.**
- Sapien syncs one object per placement element with a valid palette entry and a non-null tag, with **no test of `not placed`** (2-ce §1.6) `[read S:0x4DC800]`.
- On first creation it runs the type's place procs `[read S:0x4DC7B0]`. These are the type chain's +44 slot: biped and vehicle `0x609D50 → unit_place 0x5477C0`, weapon `0x5E8B60`, equipment `0x63D690`, scenery and placeholder `0x4047B0`, machine `0x65E550`, control `0x65EB70`, light fixture `0x65EF20` `[read S:0x90AFA0 table]`.
- Objects whose definition has a physics model (object def +140 ≠ −1) are placed `0.5 × bounding radius` above the placement position. All others go exactly at it `[read S:0x4DC800]`.

| Content | Game (MCC) | Sapien |
|---|---|---|
| Placements flagged `not placed automatically` | Not created | **Created** |
| Scenery and light fixtures outside the current BSP's leaves | Not created (2-ce §1.2) | Created; the sync has no BSP test `[read S:0x4DC800]` |
| Child-scenario placements | Merged at load | **Not merged** `[read S:0x53F2B0]`: Sapien's scenario postprocess (the `scnr` group proc) fills object names, AI conversations and BSP switch volumes, and has no merge call (2-ce §1.8) |
| AI encounters and actors | `game_initialize_for_new_map` calls `ai_place()` only `if (!game_in_editor())` `[read M:0x54D000]`. So with the editor flag set, **no actors exist at load**. Sapien's own copy of this function was not read | None at load `[inferred from M]` |
| Netgame flags, netgame equipment, starting locations | No objects (2-ce §1.7) | Markers only: editor marker models `ui\editor\markers\{normal,fire,move}` `[read S strings; 0x430560]` |
| Cutscene and cinematic placements | Created by scripts | Scripts off (below) |
| Script-created objects (`object_create`) | When the script runs | Not created: game scripts do not run |
| Level scripts | Run | **Do not run by default.** Script threads other than the console's run only when the global `run_game_scripts` is set. It is cleared at HS initialisation `[read S:0x4BE0E0 thread loop, S:0x648CF0 write, globals entry at S:0xA31194]` |
| Sound scenery | Object without a model | Placeholder object for display (2-ce §1.6) |

**World simulation in Sapien.**
- Sapien's tick runs while `game_time_globals->active` (set by `game_time_start`, which the game-start path S:0x4D9B60 calls) and `game_paused` is 0 (its default) `[read S:0x503EE0, 0x503C00]`.
- So objects update, devices move and units animate as in the game, minus scripts and AI. That the scenario-open path reaches S:0x4D9B60 was **not traced**.

### B.3 Dead units

`unit_place` `[read M:0x8D7E90; X:0x836D2760; S:0x5477C0]`, the same in all three. When `body vitality > 0` it is copied. When placement `flags` bit 0 (`dead`) is set:

1. Call `unit_ping_animation(unit, died=1, feign=0, died_flying=0, ignore_hard=0, force_hard=0, angle=0.0, damage part=−1 → 0, alignment=NULL, actual damage=1)` `[read M:0x8D77A0; X:0x836D1B28 names]`:
   - **Severity** `s-kill` (2), unless the unit's recent damage (object +168) exceeds the unit tag's hard-death threshold (+552 > 0). A fresh placement has none, so `s-kill` `[inferred]`.
   - **Direction** from the angle: |a| < 45° → 3; 45°–123.75° → 1 (a > 0) or 2; else 0. Angle 0 → **3**.
   - **Region** = damage part → **0**.
   - **Index** = `region + 11 × (direction + 4 × severity)` = **121**. Label tables `[read M:0xC47DE8]`: severity {s-ping, h-ping, s-kill, h-kill}, direction {front, left, right, back}, region {gut, chest, head, l-arm, l-hand, l-leg, l-foot, r-arm, r-hand, r-leg, r-foot}. So **`s-kill back gut`**.
   - The seat label is set to `asleep` first.
   - Exception: a biped with biped flag bit 0 set (biped datum +1240 MCC / +1228 HCEX; reads as "airborne" `[inferred]`) and biped tag flag 0x400 clear goes to animation state 24 instead. At placement the flag is not expected to be set `[inferred]`.
   - The animation is `animation_choose_random_permutation_internal(1, graph, unit damage[121])` `[read M:0x7D67E0]`: one LCG draw `r` in [0,1), then follow `next animation` (+56) until `chance` (+68) ≥ r. **Which permutation depends on the RNG state.**
   - On success: state = 25.
2. If state is 25: weapons deleted, `animation frame` (+142) = `max(0, frame_count − 4)` of that animation, body and shield vitality 0, death time = now, object flag 0x20000, unit flag 0x40 (MCC; HCEX 0x200).
3. If the graph has no animation at slot 121, the state is not 25 and the unit stays in its default pose with its vitality.

**Kit** `[tag]` (`dead.py`, all `.scenario` tags; 332 dead placements):

| Graph | Placements | Slot 121 resolves to | Frames | Pose frame |
|---|---|---|---|---|
| `characters\marine\marine` | 142 | `s-kill back gut` | 40 | 36 |
| `characters\grunt\grunt` | 72 | `s-kill front gut%0` / `%1` (permutations) | 40 | 36 |
| `characters\elite\elite` | 37 | `s-kill back gut` | 66 | 62 |
| `characters\floodcombat_human\…` | 33 | `h-kill back gut` | 48 | 44 |
| `characters\jackal\jackal` | 24 | `s-kill back gut` | 61 | 57 |
| `characters\floodcombat elite\…` | 21 | `s-kill back gut` | 59 | 55 |
| `marine_wounded\sitting_1`, `hunter` | 1 + 1 | `s-kill front gut` | 60, 70 | |
| `cinematics\animations\pilot\x30\x30` | 1 | slot missing: stands alive-posed | | |

The tool fills empty slots with fallbacks, which is why slot 121 can be named `front` or `h-kill`.

- In Sapien the world ticks (B.2), so the corpse plays its last 4 frames and stays on the final frame `[inferred]`.
- **A previewer should use the last frame of the resolved animation**, the first permutation unless an RNG is modelled.

### B.4 What Sapien draws against the game

- Sapien's `render_window` `[read S:0x505690]` runs the game's pass sequence: lightmaps, occlusion, shadows, diffuse lights, decals 2 and 3, diffuse texture, decals 0 and 1, specular, reflection mask, mirrors, cube reflections, transparent structure, fog, particles and weather, transparent water, decal layer 4, detail, transparent non-water, two fog-screen redraws, lens flares, screen flash.
- It then adds the editor overlays and `debug draw`.
- The debug-global table of tag_test (440 entries) was compared with Sapien's (472) by name and initial value. **No `rasterizer_*`, `weather`, `decals` or `render_shadows` default differs**: fog atmosphere and plane on, wireframe off, lens flare occlusion on, shadows on with convolution, detail objects on, water on, model ambient 0.
- The entries that differ are AI and debug-print toggles that exist in one build only, plus `rider_ejection` and `model_animation_compression` (Sapien only, 1).
- World content is the same. The differences are the placement and AI rules (B.2) and the absence of scripts.

### B.5 Devices and animation in the still view

- `device_add_scenario_information` `[read M:0x51C6E0]` is the HCEX rule (2-ce §10): power group or a private group (0 if `initially off`); position group or a private group (1 if `initially open`, flag 4 carried); flags 8 and 16 → device flags 1 and 2.
- Sapien runs the same place proc (machine 0x65E550) and then ticks the world (B.2). So automatic doors can open when a unit comes near, and devices settle as in the game `[inferred]`.
- A still preview takes the initial values (2-ce §10). Units other than corpses are in their idle animation.

### B.6 Editor overlays (list only)

| Overlay | Default |
|---|---|
| Marker models for spawn points, netgame flags and AI points (`ui\editor\markers\normal`, `fire`, `move`) | On in the editor (`editor_renderer.cpp` S:0x430560, 0x433C60). They are drawn only for markers whose cluster is in the camera cluster's PVS `[read S:0x433C60]` |
| Selection highlight and gizmo | On for the selection |
| `debug_objects` (+ `_bounding_spheres`, `_collision_models`, `_physics`, `_names`, `_unit_vectors`, …) | 0 (`debug_objects_root_node` 1, inert while `debug_objects` is 0 `[inferred]`) |
| `debug_structure`, `debug_structure_automatic` | 0 (1 only with `SAPIEN_NO_RENDER`) |
| `debug_portals`, `debug_leaf_portals`, `debug_leaf_index`, `debug_pvs`, `structures_use_pvs_for_vs` | 0 / −1 |
| `debug_fog_planes`, `debug_lights`, `debug_decals`, `debug_detail_objects`, `debug_camera` | 0 |
| `ai_render*` | Absent from Sapien's table (address 0) |

---

## C. Open items and features brought back

### C.1 The collision ray test (implementable)

`collision_test_vector(flags, p, v, ignore, &result)` `[read M:0x81EE60]`:
- If none of flags 0x20/0x40/0x80 is set, nothing is tested.
- The BSP flags are the low five bits; when neither bit 0 nor bit 1 is set, both are used.
- It calls `collision_bsp_test_vector(bsp_flags, collision bsp[0], 256, breakable_state, p, v, FLT_MAX, &bsp_result)` `[read M:0x8155D0; X:0x837E22D0]`, which clamps `t_max` to [0, 1]. **The segment is `p + t·v`, t ∈ [0,1].**

| BSP flag | Meaning `[read]` |
|---|---|
| 0x1 | Report surfaces entered from open space (front faces) |
| 0x2 | Report surfaces left into open space (back faces) |
| 0x4 | Ignore transitions between two leaves that both contain double-sided surfaces |
| 0x8 | Reject `invisible` surfaces (flag 2) |
| 0x10 | Reject `breakable` surfaces (flag 8) |

The walk `collision_bsp_test_vector_recursive` `[read M:0x8156C0; X:0x837E1900]` keeps state `last_leaf = −1`, `last_type = 0`, `plane = −1`, `best_t = t_max`:

```
walk(node, t0, t1):
  if node >= 0:
    N = bsp3d_nodes[node]; (n,d) = planes[N.plane]
    d0 = dot(n,p) - d;  dn = dot(n,v);  a = d0 + dn*t0;  b = d0 + dn*t1
    if (a<0 or b<0) and (a>=0 or b>=0):                   // straddles
        ts = -d0/dn
        if walk(dn > 0 ? N.back : N.front, t0, ts): return HIT
        if ts >= best_t: return MISS
        plane = N.plane
        return walk(dn > 0 ? N.front : N.back, ts, t1)
    return walk((a>=0 or b>=0) ? N.front : N.back, t0, t1)
  // leaf
  leaf = (node == -1) ? -1 : node & 0x7FFFFFFF
  type = (node == -1) ? 3 : 1 + (leaves[leaf].flags & 1)   // 3 solid, 1 open, 2 open with double-sided surfaces
  search = none
  if (F&1) and last_type in {1,2} and type == 3: search = last_leaf, check = false
  elif (F&2) and last_type == 3 and type in {1,2}: search = leaf, check = false
  elif !(F&4) and last_type == 2 and type == 2: search = (F&1) ? last_leaf : leaf, check = true
  if search != -1 and (s = leaf_surface(search, plane, t0, check)) != -1:
      S = surfaces[s]
      if !((S.flags&2) and (F&8)) and !((S.flags&8) and (F&0x10)):
          result = {t: t0, plane: planes[plane], surface: s, designator: S.plane, flags: S.flags,
                    breakable: S.breakable surface, material: S.material};  return HIT
  if leaf != -1: append leaf to result.leaves (256 max; the last slot is overwritten when full)
  last_leaf = leaf; last_type = type;  return MISS
```

`leaf_surface(leaf, plane, t, check)` `[read M:0x815AA0; X:0x837E13D8]`: for each of the leaf's `bsp2d references` (`first bsp2d reference`, `bsp2d reference count`) whose `plane & 0x7FFFFFFF == plane`:

1. Project the hit point.
   - The axis is the plane normal's dominant one (z if |z| ≥ |x| and |y|; else y if |y| ≥ |x|; else x).
   - `sign = (n[axis] > 0) != (reference.plane bit 31)`.
   - (u, w) from the table `[read M:0xB14104]`, indexed by (axis, sign):

     | (axis, sign) | (0, 0) | (0, 1) | (1, 0) | (1, 1) | (2, 0) | (2, 1) |
     |---|---|---|---|---|---|---|
     | (u, w) | (2, 1) | (1, 2) | (0, 2) | (2, 0) | (1, 0) | (0, 1) |

2. `bsp2d_test_point` `[read M:0x813D20]`: from `reference.bsp2d node`, `child = (a·u + b·w − d ≥ 0) ? right child (+16) : left child (+12)` while `child ≥ 0`. −1 = none, else surface = `child & 0x7FFFFFFF`.
3. Without `check`, return it.
4. With `check`, `collision_surface_test_point` `[read M:0x816BA0]` must also pass, else try the next reference:
   - A breakable surface whose state bit is clear fails.
   - Walk the surface's edges from `first edge`. If `right surface == s`: `v0 = end`, `v1 = start`, next = `reverse edge`. Otherwise: `v0 = start`, `v1 = end`, next = `forward edge`.
   - Fail if `(v1.w − v0.w)(q.u − v0.u) − (v1.u − v0.u)(q.w − v0.w) > 0`.

Back in `collision_test_vector` `[read M:0x81EE60]`, the structure hit is used only with flag 0x20:

| Result field | Value |
|---|---|
| `type` | 2 |
| `t`, `point` | `p + t·v` |
| `plane` | The hit plane, **negated when the designator's bit 31 is set**, so the normal faces the ray origin for a front-face hit |
| `material type` | `collision materials[material]` +18 |
| `surface index`, `flags`, `breakable index`, designator, material index | As in the walk |
| Location | First entered leaf and its cluster at +4/+8; **last entered leaf and its cluster** at +12/+16 (the hit's location) |

Further steps:
- Flag 0x40: the media (water or fog plane) of the hit cluster's fog region.
- Flag 0x80: objects in the clusters of the visited leaves.
- Flag 0x100000: the 1/4096 leaf fix-up (3-ce E.6).
- No hit gives `t = 1`.

**Check.**
- `raytest.py` cast 680 rays in a10a and 1,480 in bloodgulch (from around portal centroids, downwards, flags 0x1 and 0x3).
- Every one of the 488 and 1,372 hits lies on its plane (|d| < 0.001). Its surface's plane index equals the split plane, and the hit point passes the edge test.
- With flag 0x1 every hit surface faces the ray.
- This shows the transcription is consistent. It was **not compared hit for hit with the running engine**.
- blam-tags still has no such ray test (digest §8 #5 unchanged).

### C.2 Rules read only in HCEX, re-read in MCC

| Rule | MCC | Verdict |
|---|---|---|
| `unit_place` | `[read M:0x8D7E90]` and Sapien `[read S:0x5477C0]`: the same steps and the same `frame_count − 4` (B.3) | Same |
| `encounter_create` | `[read M:0x4CED80]`: actor count normal (+124) on easy and normal, the mean on hard, insane (+126) on impossible; `cryo_tech` and `fetch` special-cased | Same. The difference is in `encounters_create_for_new_map` `[read M:0x4D2FB0]`: it runs only when the AI globals flag bit 1 is set, and also creates an encounter flagged `not initially created` when its index equals a global (likely a debug override, not identified) |
| Device poses | `device_add_scenario_information` `[read M:0x51C6E0]` | Same as 2-ce §10. `device_preprocess_node_orientations` was not re-read in MCC |

### C.3 Mirrors

The path is on record: 3-ce D.5 (conditions, mirrored camera, oblique clip at the plane, what is drawn, how the main view samples it). This round adds the visibility side (A.3):
- The mirror is found from the camera cluster's PVS.
- The eye must face the mirror plane (or be within 0.1).
- The mirrored view's visibility starts from the mirror's cluster with the mirrored eye and flipped hull winding.
- Sky, fog and weather stay the real camera's.

Orientation in the target: `up` is negated after reflection and `env_reflection_mirror.vsh` samples at the fragment's own screen position without a flip, so the image lines up with no extra transform (3-ce D.5.2/D.5.4). Nothing further is unread on this path except the glass reflection pass body (MCC 0x84ED40).

### C.4 Weather

Not reached this round. The selection, motion and draw are in 3-ce D.1. The open part, whether the effect vertex shader applies `F` to weather sprites, is unchanged.

### C.5 Decal bias and order, dynamic-light constants, flare history

Not reached. One fact on decal order: decals draw per rendered cluster in `traverse_cluster` order (the depth-first order of first visit), and inside a cluster in the cluster's decal list order `[read M:0x827110; X:0x83711270]`.

### C.6 Digest §8 items closed in passing

| Item | Status |
|---|---|
| Dead-unit pose | Closed (B.3) |
| Rules read in the 360 build only | Closed (C.2) |
| 1-ce open item 13 (camera-outside argument) | Closed (A.2) |
| Mirror image orientation | Closed (C.3) |

---

## D. What stays open

| Item | What would settle it |
|---|---|
| Hit-for-hit agreement of the ray port and the portal walk with the running engine | Capture or instrument MCC (reference captures are off for now); or port A.3 to Python and compare visible-surface counts with Sapien's `debug_portals` view |
| Whether Sapien's scenario-open path starts game time (so the world ticks) | Trace S:0x4D7A50 → S:0x4D9B60 from the open command |
| Sapien's own `game_initialize_for_new_map` (AI skip assumed from MCC) | Find its counterpart in S (the call before `objects_place`) |
| Biped flag bit 0 at placement (the state-24 death branch) | Read `biped_new` / `biped_place` in MCC for the initial biped flags |
| The encounter "force" global in M:0x4D2FB0 | Name it through the debug-global table and its writers |
| Leaf-map readers outside debug | An operand scan for sbsp +624/+636 in tag_test |
| Weather fog, decal depth bias, dynamic-light specular and gel constants, lens flare history (C.4, C.5) | As in digest §8; not reached |
| `device_preprocess_node_orientations` in MCC | One decompile against X:0x837B4C88 |

---

## E. Function names added to tag_test (saved)

`dequantize_byte_to_real_rectangle3d` 0x894BE0, `planes_intersect_rectangle` 0x894D10, `portal_hull_from_points` 0x894F10, `structure_visibility_build_surfaces` 0x8951B0, `…_traverse_clusters` 0x8953F0, `…_traverse_leaf` 0x8955B0, `…_traverse_node` 0x895850, `structure_visibility_find_objects` 0x896430, `structure_visibility_traverse_cluster` 0x896530, `structure_visibility_traverse_surface_lists` 0x896B60, `structure_bsp_get_cluster_pvs` 0x8915D0, `render_frustum_cube_visible` 0x82A660, `render_frustum_triangle_visible` 0x82AD60, `render_frustum_sphere_visible` 0x82AB20, `render_frustum_get_projection_bounds` 0x82A9D0, `render_camera_build_clipped_frustum_bounds` 0x827B20, `convex_hull2d_intersect` 0x7ACD60, `convex_polygon3d_clip_to_plane` 0x7AEFE0, `sphere_intersects_cluster_portal` 0x896F50, `structure_clusters_in_sphere` 0x897570, `structure_clusters_in_sphere_recursive` 0x8976B0, `structure_clusters_in_cone` 0x897350, `cluster_partition_reconnect` 0x88DE30, `object_reconnect_to_map` 0x8059F0, `scenario_location_from_point` 0x8717F0, `collision_bsp_test_vector_recursive` 0x8156C0, `collision_leaf_test_vector` 0x815AA0, `bsp2d_test_point` 0x813D20, `collision_surface_test_point` 0x816BA0, `unit_ping_animation` 0x8D77A0, `animation_choose_random_permutation_internal` 0x7D67E0, `encounters_create_for_new_map` 0x4D2FB0, `encounter_create` 0x4CED80. All carry the HCEX name of the function they match by structure and asserts.
