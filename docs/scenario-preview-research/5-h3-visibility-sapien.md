# 5 — Halo 3 (MCC): portal visibility, what Sapien shows, features brought back

Round 4. Reads `4-h3-odst-digest.md`, `1-h3-level.md` and `2-h3-placed.md` and does not repeat them. Sources
this round: MCC `halo3.dll` (M), MCC `halo3_sapien.exe` (S), MCC `tool.exe` (T), the Xbox 360 build of
8 March 2007 (X), Ares (A), and kit tags (`[tag]`, read with `blam-tag-shell inspect --json`; the census
script was `r4-h3/vis_census.py` in the session scratch folder). Addresses belong to this round's databases.
Functions renamed this round: 38 in M, 12 in S, none in T or X; all databases are closed.

Where several functions in M's visibility code would not decompile ("function frame is wrong":
`visibility_build_region_from_projections` `0x18025487C`, `build_working_portal_stack_traverse_portals`
`0x18025398C`), I read their disassembly (541 and 322 instructions) next to Ares and X instead. No function
was redefined.

## Short answers

| Question | Answer | Mark |
|---|---|---|
| Does the camera draw use the zone-set PVS? | **No.** The camera is a frustum flood through cluster portals, from the camera's cluster, every frame. In M the PVS shape needs collection flag `0x40` (use PVS), and no camera caller sets it (`debug_pvs`/`debug_pvs_render_all` are compiled out of M) | [read M:0x1801B8148, 0x180295DC0] |
| What does the PVS do, then? | It decides what is **active**: object activation, when decals are built, weather, door-closed rows. It also supplies three things the draw reads: the audio-cluster bit vector and neighbour lists (they change the portal flood), the attached sky index (which clusters the sky object lives in), and the visible sky index (the decorators' and object lighting's sky) | [read A, M] |
| Where is the camera? | A point-in-BSP walk of each active BSP's collision `bsp3d` in index order. The leaf index goes into sbsp `leaves[]` (1 byte = cluster). MCC adds a 12-byte-node "large collision bsp" variant, used when `collision bsp` has no element | [read M:0x18016A4C4, 0x18009BE68] |
| Camera in no cluster? | The last cluster it was in. If there was none, or that BSP is inactive: the **first active BSP**, cluster `min(stored, count−1)`. The stored cluster starts as 0xFF, so a camera that has never been inside starts from that BSP's **last** cluster. The portal flood then runs from there with the true camera position. Sapien uses the same view class and rule | [read M:0x180279938; S:0x1407EED20] |
| The per-frame flood | A breadth-first queue of "working portals" (≤ 256). Each holds a 2-D convex hull in the camera's projected plane. The view's frustum hull is the seed; for each portal of a cluster, the hull is intersected with the portal's projected outline; a non-empty result (≥ 3 points) opens the far cluster. Facing, one-way, no-way, door activity and parent-chain repeats are tested. Each reached cluster gets one frustum **volume per merged hull rectangle** (≤ 128 clusters, ≤ 512 volumes) | [read M asm; A] |
| What the result gates | Cluster parts (all parts of a visible cluster mesh; MCC narrows them with a per-mesh MOPP plane query), instances (through cluster `instance buckets`, sphere against that cluster's volumes, then fade), objects and lights (cluster partitions, sphere against volumes), the sky (attached sky index), decals (any of four cluster references visible), decorators (visible clusters) | [read A; M for instances] |
| Several BSPs | One flood across all active BSPs; seams copy a working portal into the matched cluster of the other BSP. Clusters are matched by `cluster mapping[].cluster center` within 0.2 world units | [read A; M calls] |
| Doors | A door portal stops the flood while its machine sits at position 0 and is not moving. The portal-to-machine map is `zone set pvs[]/portal=>device mapping` (populated in `040_voi`) | [read A; M asm bit test; tag] |
| Secondary views | Lights (up to 6 projections each), object shadows, texture cameras (optional single-cluster mode) run the same flood. Weather occlusion uses the sphere flood. Halo 3 has no mirrors: "mirrored cameras do not work" | [read A, M] |
| MCC against Ares | The flood is the same in every constant read. MCC adds the large-collision-BSP planes, threading, an instance draw-order key and hardware occlusion queries for instances. **The 360 build of March 2007 has no audio-cluster logic at all** | [read M, A, X] |
| Sapien's default view | Zone set **0** after the load-time pass, which keeps `all` and debug zone sets (it drops them only when building a cache). One zone set at a time, switched in a dialog | [read S:0x140417ED0, 0x1403ECA60, 0x1400A9510] |
| Sapien placements | Like the game, plus a GUI option **"Draw objects not created automatically"** (default off) that also creates `not automatically` placements. No multiplayer filtering in the editor create path. `startup` placements skip the BSP test. Squads are not placed | [read S:0x14095F890, 0x140062410; .rsrc dialog 228] |
| Sapien scripts | **Off by default** in GUI Sapien (`run_game_scripts` = 0); a menu command turns them on ("game scripts enabled") | [read S:0x140483130, 0x14010CCC0] |
| Fog's blended path | Both portal helpers are now read, M and A agree (§C1) | [read M:0x1801BD334; A] |
| Tessellated water | MCC runs entry 15 each frame while `render_water_tessellated` (default 1) is set, and passes that flag to the shading pass as a bool | [read M:0x18028443C, 0x1802814D4, 0x18028250C] |

---

## Part A — Visibility

### A1. Data the visibility system reads

Counts are `[tag]` from the census. V = `040_voi` (9 BSPs, 19 zone sets, 18 zone-set PVS). G = `guardian`.
E = `s3d_edge` and K = `s3d_avalanche` (MCC-added maps, newer layout).

| Data (kit field names) | Read by | Kit V | Kit G / E / K | Who builds it |
|---|---|---|---|---|
| sbsp `clusters[]` (280 bytes in M): `portals[]` (short portal indices, block at +0x3C), `mesh index` (+0xD8), `seam indices[]` (+0xDC, char), `scenario sky index` (+0x18), `flags` (+0x2E; options `one way portal`, `door portal`, …), `instance buckets` via the cluster mesh | flood, gates | 1–32 clusters per BSP; 1–8 portals per cluster | G 26, E 47, K 41 | tool, structure import (`structure_build_portals.cpp`; "built clusters - %d clusters %d portals") [read T strings] |
| sbsp `cluster portals[]` (40 bytes): `back cluster` = cluster_indices[0], `front cluster` = [1], `plane index` (into the collision planes), `centroid`, `bounding radius`, `flags` (bit 0 ai can't hear, 1 one-way, 2 door, 3 no-way, 4 one-way-reversed, 5 no one can hear), `vertices[]` (point) | flood, sphere flood, fog weights | 0–61 per BSP; 3–23 vertices; flags: `door` in every BSP, `no-way` 33 in BSP 040 | G 51, E 130, K 99; no flags | tool import [read A:structure_bsp_definitions.h; M offsets] |
| sbsp `leaves[]` (1 byte: cluster) | location | 1–14,549 per BSP | G 11,305 | tool import |
| collision `bsp3d nodes` and `planes` in `resource interface/raw_resources[0]/raw_items/collision bsp[0]`, or `large collision bsp[0]` | location; portal planes | `collision bsp` 1 everywhere | G, E: `collision bsp` 1; **K: `collision bsp` 0, `large collision bsp` 1** | tool import |
| scenario `zone sets[]`: `pvs index`, `flags`, `bsp zone flags` | everything | 19 sets; masks from 1 to 0xFF (`all`, flags 2 = debug) | 1 set each | authored; the load pass edits it (§B1) |
| scenario `zone set pvs[]` (44 bytes): `structure bsp mask`, `version` (8), `bsp checksums[]`, `structure bsp pvs[]` | activation; draw via the three items below | 18 elements, all checksums match | **G and E stale** (25/26 and 46/47 clusters, checksum differs); K checksum differs, counts match | tool and Sapien rebuild it when it is stale (rule below) [read T:0x140991EF0] |
| `structure bsp pvs[]` (84 bytes): `cluster pvs[]/cluster pvs bit vectors[]/bits[]`, `cluster pvs doors closed[]`, `attached sky indices[]`, `visible sky indices[]`, `mutiple skies visible bitvector[]`, `cluster audio bitvector[]` (+0x3C), `cluster audio cluster neighbors[]` (+0x48) | see rows below | rows see 4–42 clusters | G audio bitvector **0 dwords** | same builder |
| `cluster audio bitvector` and `…neighbors` | **the flood** (§A3 steps 1, 5) | BSP 020: cluster 1; BSP 040: clusters 3–7 (= 6 `cutscene flags` named `audio_cluster1…6`) | none | T `0x14098E0A0`: a cluster is an audio cluster if it holds a scenario `cutscene flags[]` element whose `name` begins with `audio_cluster`. Its neighbours are the audio clusters across its own portals [read T] |
| `attached sky indices` | sky object's clusters (§A4) | the cluster `scenario sky index`: 0 for 1–2 clusters per BSP, else −1 | G: one cluster 0 | T `0x14098F620`: copy of cluster `scenario sky index`; values outside `skies[]` → the BSP's `structure bsps[]/default sky` [read T] |
| `visible sky indices` | decorators, object sky light, atmosphere sun (M `0x1802316DC` callers) | 0 almost everywhere | G 0 ×25 | T `0x14098F620`: starts from the attached index and is widened over PVS-visible clusters ("cluster #%d#%d can see more than %d skies", cap 8); that middle part was not read |
| `portal=>device mapping[]` per BSP: `device portal associations[]` (`device id`, `first game portal index`, `game portal count`), `game portal to portal map[]` (`portal index`) | door portals (§A3) | 1–32 associations per zone-set PVS | 0 | T `0x14089E9C0` ("initializing game portal to portal mappings"; asserts `portal.test_bit(_cluster_portal_door_bit)`) |
| `structure seams` (`stse`) + sbsp `seam identifiers[]` (`seams identifier`, `edge mapping[]`, `cluster mapping[]/cluster index, cluster center`) | seam copies (§A5) | 10 identifiers per BSP; `cluster mapping` present | single-BSP maps: none | tool import |
| sbsp `instanced geometry instances[]`: world bounding sphere (+64), `fade pixels start/end` (+108/+110 as shorts); scenario `structure bsps[]/default instance fade start/end pixels` (V: 30/15) | instance gate | ready | ready | tool import |

**Stale-PVS rule** (T `0x140991EF0`, called from the shared zone-set activation `0x140891D70`). The zone
set's PVS is rebuilt when `version` < 8, when `bsp checksums` count ≠ popcount(mask), or when any checksum ≠
that BSP's import checksum. The rebuild covers rows, door rows, sky indices, and (unless a tool mode byte is
set) the audio data. [read T] For a previewer: reuse the stored arrays when they match; otherwise build the
audio arrays by the rule above, and the attached sky from cluster `scenario sky index` with the
`default sky` fallback. The PVS rows themselves are not needed to draw.

What M's flood reads for an unbuilt PVS: the audio bit vector is indexed with no count check, so a stale
PVS with fewer clusters reads past its end. A missing vector would be a null read. [read M asm `0x180253BB4`–`0x180253C48`]

### A2. Where the camera is

| Step | Rule | Mark |
|---|---|---|
| Point → leaf | For each BSP bit 0..15 of the active mask, in order: `structure_bsp_get_collision_bsp_or_large_mcc` (`0x18016A3DC`). If `collision bsp` count = 1, use `collision bsp[0]`; otherwise use `large collision bsp[0]`. Walk from node 0 and stop at the first BSP that returns a leaf | [read M:0x18009BE08, 0x18009BDB8] |
| Compact node (8 bytes, the kit's `node data designator` int64, little-endian) | `plane` = signed bits 0–15; `back child` = signed 24 bits at 16–39; `front child` = signed 24 bits at 40–63. Go to front if `dot(n, p) − d ≥ 0`, else back. Bit 23 of the child set = leaf, leaf index = child & 0x7FFFFF; child −1 = outside | [read M:0x18016A4C4 asm; tag: node 0 of V BSP 000 → plane 3740, back 1, front 6874] |
| Large node (12 bytes) | `plane` int32, `back` int32, `front` int32; a negative child is a leaf, leaf = child & 0x7FFFFFFF; −1 = outside. Planes are 16 bytes (n, d) in both forms | [read M:0x18016A4C4] |
| Leaf → cluster | sbsp `leaves[leaf]` (1 byte) = cluster index; reference = (bsp byte, cluster byte) | [read M:0x18009BE68] |
| No leaf | `c_world_view::get_starting_cluster` (M `0x180279938`): use the stored cluster if its BSP is still active; else the first active BSP, cluster = `min(stored, count−1)`, with stored = 0 → 0. The constructor stores 0xFFFF, so the first fall-back is the **last** cluster of the first active BSP | [read M; S `0x1407EED20` constructor, A:render_view.cpp:306] |
| Sapien | Same `c_player_view` layout and constructor. After a zone-set switch, if the camera is in no cluster, Sapien moves it to `cluster portals[0].centroid` of the first active BSP ("Could not teleport camera into the new BSP" otherwise) | [read S:0x1400A9510] |
| Starting in an audio cluster | `visiblility_find_best_initial_cluster_reference` (M `0x18025464C`): when the start cluster's audio bit is set, start instead from the first neighbour across its portals whose audio bit is clear | [read A; M call] |

### A3. The per-frame build

`render_visibility_camera_collection_compute` (M `0x180295DC0`) builds one projection and calls
`c_visibility_collection__compute_mcc` (M `0x1801B8148`). It passes type camera, radius 1024 and flags
`single_cluster_only << 8`.

**Projection** (A `render_visibility_build_projection`): `basis_to_world` = (left = up, up = −forward,
forward = left × up), position = camera; near plane = camera forward at `z_near`, far = `z_far`; the
seed hull is the 4-corner polygon of the projection bounds (x/z, y/z at z = −1).

**Shape choice** (M `0x1801B8148`): non-camera collections, or flag `0x40` clear → shape =
sphere if `projection count == 0` or (`radius < 3.0` and flag `0x80` clear), else projections. Shape PVS only
for a camera with `0x40`. The camera therefore always takes the projections path.

**Flood** (`visibility_build_region_from_projections`, M `0x18025487C`, once per projection):

1. Seed working portal: hull = frustum hull, bounds = frustum bounds, `nearest_z` 0, cluster = start. Copy it
   (same hull) to every seam-matched cluster and, as `do_not_traverse`, to every audio neighbour of the start
   cluster.
2. Dequeue a working portal (queue 256, circular). Skip it if `do_not_traverse`. For each portal index of its
   cluster:
   - skip if the portal has flag **no-way** (bit 3);
   - skip if the far side is an audio cluster and this side is not (`!alt_is_audio || is_audio`);
   - **transform** the portal once per projection (cache ≤ 512 portals; point stack 5,120): vertices to
     basis space; clip against z = 0 (plane (0,0,−1), epsilon 0.0078125); project x/z, y/z with scale −1/z;
     `nearest_z` = min(−z).
     **Facing** from the signed distance of the camera to the portal plane: if |d| > 0.015625: no points →
     none, < 3 points → degenerate, else d ≥ 0 → above (= front side), d < 0 → below; points are reversed for
     below. If |d| ≤ 0.015625: degenerate if the camera projects inside the portal polygon or any point
     survived, else none.
     Degenerate with the camera inside the portal: hull = the whole frustum hull, `nearest_z` ≤ 0.015625.
     Degenerate otherwise: hull = its bounds grown by 0.00390625, as a rectangle. If far-bounded and
     `nearest_z > z_far`: none;
   - accept if (below and the current cluster is the back cluster and not one-way) or (above and current is
     front and not one-way-reversed) or (degenerate and (neither flag, or one-way with current front, or
     one-way-reversed with current back));
   - and the 2-D bounds of the current hull and the portal hull overlap;
   - and this portal is not already in the working portal's parent chain;
   - and the portal is **active** (doors, below);
   - then intersect the two convex hulls (`convex_hull2d_intersect_new`, epsilon 1e-4; if it fails, keep the
     current hull). **≥ 3 points** → new working portal for the far cluster with that hull, its bounds and the
     portal's `nearest_z`. Enqueue it, copy it to seam-matched clusters, and add `do_not_traverse` copies for
     the far cluster's audio neighbours that are not already in its parent chain.
3. **Merge** per cluster: two working portals of one cluster merge when the area of their combined bounds
   < 1.5 × the sum of their areas. The first is killed and the survivor takes the union rectangle and the
   smaller `nearest_z`.
4. **Region**: each cluster reached (≤ 128) gets, per surviving working portal, a `visibility_volume`
   (≤ 512). It is built from the **rectangle** `hull.bounds`, not the polygon: four side planes through the
   camera and the rectangle edges, the camera near plane, and the far plane at `z_far`; outward normals. The
   cluster list is sorted by (bsp, cluster) descending order of the comparator.

Limits: overflow of the queue, stack or cache sets a failure flag and drops the rest. Nothing else (no depth
limit) stops the flood. Constants from M asm: queue 0x100, point stack 0x1400, hull 0x80 points, transformed
portals 512 per projection, 32 dwords of activity flags per BSP (1,024 portals). [read M asm; A matches]

**Doors** (A `visibility_portal_activation.cpp`, `device_machines.cpp`; M reads the TLS bit vector at
`+0x548`, `0x180253D86`–`0x180253DC0`):
- At BSP activation every portal is set active. Then each `device portal association` is matched to a live
  machine by `device id`, which gives the machine its game-portal range.
- Each update, `machine_update_occlusion` sets that range's portals active ⇔ (the machine can move and its
  position group's desired value ≠ 0) or position ≠ 0. A closed, idle door therefore **blocks the flood**.
  A deleted machine reopens its portals.
- For a still view: devices at rest (`2-h3` §12); a door at position 0 hides what lies behind it.

**Secondary views running the flood** [read A; M call sites]:

| View | Projections | Start cluster | Flags |
|---|---|---|---|
| Player camera | 1 | §A2 | single-cluster 0 |
| Texture camera (`c_texture_camera_view`, M `0x1802A5ACC`) | 1 | its camera's location | single-cluster = camera flag 0x400 |
| Light (`c_lights_view::compute_visibility`, M `0x1802A4310`) | ≤ 6 from `light_build_visibility_projections` | the light's location | 0 |
| Object shadow (`c_lightmap_shadows_view`) | ≤ 6 | the object's location | 0 |
| Weather occlusion (`c_occlusion_view`, M `0x1802B6E3C`) | 0 → sphere flood, radius = √(e.j² + e.k²) of the box | cluster at the camera point | ignore objects (0x20) |

`c_reflection_view` exists in S's view list; it was not read.

### A4. What the result gates

| Item | Rule | Mark |
|---|---|---|
| Cluster | Visible if reached and `mesh index` is valid; every visible cluster draws its mesh. Parts: MCC queries the mesh's `per mesh mopp` with each volume's six planes and draws only the hit parts. A previewer that draws every part of a visible cluster draws the same pixels, since this step only narrows | [read A:visibility_collection_structure.cpp; M `0x180250E14` structure] |
| Instance | Reached only through `instance buckets` of a visible cluster's mesh, marked once per frame across clusters. Test: the world bounding sphere against **that cluster's** volumes (`visibility_volume_test_sphere`: outside if some plane distance > r; fully inside if every distance < −r). Then fade: start/end = engine defaults **36/30 pixels** (M `0x1808A2F64`/`68`), overridden by the BSP's `default instance fade` (if start > 0 and start > end), then by the instance's own (if start > 0 and start ≥ end). Alpha = clamp((projected diameter px × throttle − end)/(start − end)); 0 → not drawn. Then the MCC occlusion-query filter (`instance_occlusion_query_alpha_mcc`, `0x1802ABA58`): occluded last time → alpha 0. A partly visible instance with radius > 6 keeps a per-cluster bit list | [read M:0x180250E14; A] |
| Instance draw order (MCC only) | A 16-bit key per visible instance: min over the 8 box corners of view depth × 100, clamped to 10,000, with bit 15 set unless the camera point lies inside the instance's local bounding box. This is round 1 §13 item 4 (sort key at record + 12); it orders draws only | [read M:0x180250E14] |
| Object | Objects sit in cluster partitions. On (re)connect, location = cluster of the centre of mass (if inside the bounds sphere), else the attached bounds centre. The cluster set = `structure_clusters_in_sphere(location, attached bounds centre, attached bounds radius)`: a flood through portals that the sphere touches, plus seams. An object **outside every leaf gets no clusters and is never drawn**, unless it has cinematic visibility (all clusters). Per visible cluster: bounding sphere against the volumes; if not visible but casting a shadow, the shadow's bounds are tested instead | [read A:objects.cpp:8388–8470, cluster_partitions.cpp:118] |
| Sky | The sky object's partition is overridden. It sits in every active cluster whose **attached sky index** = its sky index. It is collected (not drawn as an object) when one of those clusters is visible; only `skies[0]` of that list draws | [read A:scenario_sky.cpp:144; visibility_collection_objects.cpp] |
| Lights | Light partition, same sphere flood from the light's location; per visible cluster, light sphere against volumes; camera collections only | [read A] |
| Decals | A decal system is submitted if any of its 4 cluster references is visible | [read A] (1-h3 E.1.5) |
| Decorators | Per visible cluster `decorator groups` | [read A] (1-h3 E.7, 2-h3 §5.4) |
| Effects, particles | Not gated by this region in what was read. Weather starts from the active PVS (§C4) | not read |
| Water | Visible water = water-flagged parts of visible clusters | 1-h3 B.1.3 |

### A5. Several BSPs

- One flood over all active BSPs.
- Seam data: `structure_seams_connect` (A `structure_seams.cpp:233`) maps seam slot *i* to sbsp
  `seam identifiers[i]`. Two BSPs share the slot only if their identifiers there are equal (≤ 64 seams,
  2 BSPs a seam). Clusters on a seam are matched by `cluster mapping[].cluster center` within **0.2** world
  units (≤ 32 a seam).
- `structure_seams_connected_cluster_references_get` (M `0x180169D8C`) returns the matched clusters. The flood
  copies the working portal there unchanged, so the far BSP's cluster gets the same frustum. The same applies
  to the sphere flood (`structure_clusters_in_sphere`, M `0x1801BD724`) and thus to object, light and fog
  cluster sets. [read A; M calls]

### A6. Culls on top

Object LOD and fade: `2-h3` §11. Instance fade: §A4 above (defaults now read). Decorator distance:
`2-h3` §5.4. Flare occlusion: `1-h3` E.6. MCC instance occlusion queries: §A4.

### A7. MCC against Ares and the 360 build

| Item | M | A | X (Mar 2007) |
|---|---|---|---|
| Flood algorithm, limits, epsilons | as §A3 | same | same structure |
| Audio clusters (start shift, no entry from non-audio, neighbour copies) | yes | yes | **absent** (no caller of the audio functions in `0x82BAF2F0`/`0x82BAFF10`) |
| PVS shape for the camera | only by flag 0x40; no caller | also `debug_pvs`, `debug_pvs_render_all` | `debug_pvs` |
| Collision planes / leaf walk | compact **or large** BSP | compact only | compact |
| Object collection | on a worker thread when enabled | inline | inline |
| Instance draw-order key, occlusion-query alpha | yes | no | no |
| Structure cluster record | 280 bytes, same offsets as A | 280 | — |

### A8. What the previewer's engine must provide

| Query | Reads | Notes |
|---|---|---|
| `leaf_from_point(bsp, p)` | collision `bsp3d nodes`, `planes` (compact or large), sbsp `leaves` | §A2 |
| `cluster_from_point(p)` | active BSPs in index order | first hit wins |
| `starting_cluster(camera)` | above + stored cluster | §A2 fall-back |
| `transform_portal(portal, projection)` | `cluster portals[]` (`vertices`, `plane index`, `flags`), collision planes | clip, project, facing, degenerate cases |
| `hull_intersect(a, b)` | 2-D convex polygons ≤ 128 points | Sutherland–Hodgman on convex hulls is equivalent for convex input `[inferred]` |
| `flood(projection, start)` | clusters `portals[]`, zone set + `structure bsp pvs[]` audio data, portal activity, seams | §A3 |
| `volume_build(rect)` / `volume_test_sphere` | camera basis, near, far | outward planes |
| `clusters_in_sphere(start, c, r)` | `sphere_intersects_cluster_portal_internal` (§C1), seams | objects, lights, fog |
| `seam_map()` | `stse` + sbsp `seam identifiers[]` | 0.2 centre match |
| `portal_active(bsp, portal)` | `portal=>device mapping`, machine position | doors |
| PVS repair | `cutscene flags` named `audio_cluster*`, cluster `scenario sky index`, BSP `default sky` | for stale PVS (G, E, K) |

---

## Part B — What Sapien shows

### B1. What Sapien loads

| Fact | Rule | Mark |
|---|---|---|
| Load-time pass (`scenario_postprocess_zone_sets`, S `0x1403ECA60`) | Drop invalid BSP bits and empty zone sets. Drop `internal` (flag 0x4) sets. **Only when building a cache:** also drop debug (flag 0x2) sets, sets named `all`, and sets holding every BSP whose name contains a whole-word `all`. Then, if none are left, create one zone set per valid BSP, named after it, flag 0x4. Required+forbidden designer zones → required | [read S] |
| Initial zone set | `main_game_start` (S `0x140417ED0`): `clamp(options.initial_zone_set_index, 0, count−1)`. The option comes from a global that is zero at start (`.bss` `0x143856D68`); only two HaloScript commands write it (handlers `0x140646B20`, `0x140644410`). **Sapien opens zone set 0**: V → "intro" (BSP 000 only); single-zone-set multiplayer maps → their one set | [read S] |
| Switching | Menu → zone-set dialog (resource 0x102) → `main_switch_zone_set`; "switched zone set to %s"; one zone set at a time. Showing every BSP together is possible only through a zone set holding them all (V's `all`, kept in Sapien) | [read S:0x1400A9510, 0x140087380] |
| Game PVS in Sapien | GUI Sapien takes the active PVS from the **editor camera's cluster** row; the game takes it from the players (`game_compute_pvs_editor_or_players_mcc`, S `0x140422150`) | [read S] |
| The "editor predicate" | The byte at `0x142987FC8` is set at start-up when the command line holds `SAPIEN_NO_RENDER` (S `0x14009F6BA`). Predicate true = **normal GUI Sapien**. This answers `2-h3` §1.11's "what sets it" | [read S:0x14009F5C0] |

### B2. Which placements Sapien creates

The editor creator `object_new_from_scenario_editor_mcc` (S `0x14095F890`) is used both for the GUI
refresh and for zone-set creation.

| Placement | Sapien (GUI) | Game | Mark |
|---|---|---|---|
| `not automatically` | Created only when **"Draw objects not created automatically"** is on (checkbox 1050 in the object options dialog; default 0 at `0x1412E0E10`). Toggling it re-runs the creator (`0x1400C12A0`). Script `object_create` (`0x14095FEC0`) always creates | never at load | [read S; .rsrc] |
| BSP test | `can attach to bsp flags` & active mask ≠ 0, then the placement's position (else its transformed bounding centre) must be in an active BSP (leaf or sphere, `0x1409618B0`). Bypassed when (`startup` set and `not automatically` clear) or the parent object exists | same flags (2-h3 §1.3) | [read S:0x140960BD0, 0x14095DC60] |
| `pvs bound` | GUI: created like any other (predicate true) | created on cluster activation | [read S; 2-h3 §1.11] |
| Palette NONE | not created | same | [read S] |
| `never placed` | no test in this creator | skipped (G `0x18037867C`) | [read S] — negative over `0x14095F890` only |
| Multiplayer filters, `game engine flags`, symmetry, map-variant palette | **none in this creator** (no `c_map_variant` call) | §1.10 of 2-h3 | [read S] — negative over `0x14095F890` and its callees read |
| `only visible in editor` definitions | outside Forge the game hides them; in Sapien they draw `[inferred]` from the name; Sapien's hide path not read | hidden | — |
| Squads, starting locations | not placed (menu "Place squads"; 2-h3 §10) | `initially placed` only | 2-h3 §10 |
| Cinematic and script objects | not created (scripts off, below) | not created | [read S] |
| Startup scripts | **Not run.** `run_game_scripts` is `!GUI` (S `0x140483130`). The script update runs only command scripts (type 4) when it is off (`0x140483EC0`); menu id 0x80 (`0x14010CCC0`) toggles it | run | [read S] |

### B3. World content and default settings

| Item | Default in Sapien | Mark |
|---|---|---|
| `render_objects`, `render_instanced_geometry`, `render_sky`, `render_decorators`, `render_water`, `render_water_tessellated`, `render_water_interaction`, `render_lights`, `render_lightmap_shadows`, `render_lens_flares` | 1 (loaded `.data`) | [read S globals table] |
| `render_default_lighting`, `debug_pvs*`, `visibility_debug_*`, `render_light_opaque`, `render_pc_albedo_lighting` | 0 (`.bss`) | [read S] |
| Object options: "Don't draw objects" 0; "Only draw selected items" 0; "Draw transparent geometry" 0 (its reader `0x1406EE4F0` concerns editor drawing of some object types, not structure) | as read | [read S:0x140062410] |
| Decorators | Sapien skips the decorator bake at BSP load (2-h3 §5.6) | 2-h3 |
| Structure, sky, decals, atmosphere | same renderer; no Sapien-only override found | — |

### B4. Device and animation state

Devices follow `2-h3` §12 (group initial values). Sapien's game loop keeps running in editor mode (the
zone-set editor pauses it: "SIMULATION PAUSED WHILE EDITING ZONE_SETS"). With scripts off and no units near,
devices stay at their initial positions. Door portals therefore follow those positions (§A3). [read S
strings; A] Animated objects that tick (gears, flocks) keep moving; a still preview has to choose a time.

### B5. Editor overlays (list only)

From S source names, globals and RTTI; which are on by default was read only for the globals listed:
- portal and cluster debug (`visibility_debug_portals`, `…_visible_clusters`, `…_audio_clusters`; off);
- `structure_cluster_renderer.cpp`; `simple_marker_renderer.cpp` (markers);
- trigger volumes (`trigger_volume_picker`); light volumes (`light_volume_rendering`);
- AI hints (`ai_hint_*_picker`), firing points, squad starting-point names
  (`c_squad_starting_point_name_render_game_view_message_handler`);
- decorator brush, cubemap and camera points (`camera_point_game_view_message_handler`);
- object names, selection handles ("Active marker handles");
- fog debug (`render_debug_structure_*fog*`; off).

---

## Part C — Features brought back into scope

### C1. The fog's blended path: the two portal helpers

| Helper | Rule | Mark |
|---|---|---|
| `sphere_intersects_cluster_portal_internal(portal, planes, p, r)` | d = plane distance. False unless \|d\| < r and \|p − centroid\|² < (r + bounding radius)². Project p onto the plane, then drop the axis of the largest \|n\| component (index pattern from table `0x180768EF0`). Circle radius √(r² − d²). Inside the 2-D polygon test: false if for any edge the point lies outside by more than the circle radius (cross² > len² · ρ², cross > 0); else true | [read M:0x1801BD334; A:structures.cpp:680] |
| `structure_distance_to_portal(portal, p)` | v = p − centroid; split along n into parallel (distance d = v·n) and perpendicular (q² = \|v⊥\|²). If q² ≤ R² → \|d\|; else √(d² + (√q² − R)²), R = `bounding radius` | [read A:structures.cpp:647]; M copy not located |
| `structure_clusters_in_sphere` | Seed: start + seam-matched clusters (marked). Stack flood; each popped cluster is emitted; seams pushed; a portal is crossed if the far cluster is unmarked and the sphere touches the portal | [read M:0x1801BD724 calls; A] |

With D.2.2 of round 1 the blended fog weights are now implementable.

### C2. Water: the tessellated path

- `c_water_renderer::update_water_part_list` (M `0x1802814D4`) copies `render_water_tessellated` (default 1,
  `0x1808AC5A5`) into `0x1808AC5A4` each frame. `render_water` (`0x18028443C`) then runs the
  **entry-15 pass** (`0x18028237C(15)`) with depth mode 2 and colour writes on before the shading pass.
- The shading setup (`0x18028250C`) sends the same flag to the pixel stage as a bool constant.
- Whether entry 15 emits triangles in MCC (round 1 B.6 said it draws nothing) was not re-read. The entry-15
  branch of `0x18028250C` binds no vertex streams in the part read.
- To settle it: the rest of `0x18028250C` for `n10 = 15`, and the `water_tessellation` HLSL entry.

### C3. Flocks

- Creation: `2-h3` §9 (`flocks[]`, active `bsp`, `not initially created`).
- Placement: `flock_place` (M `0x1805DE038`; A `ai_flocks.cpp:253`) needs a valid `creature palette` entry and
  `flock palette` entry. Flag `initially stopped` → not emitting.
- Boid creation (`flock_create_creature`, A `:897`) picks a source:
  - `one creature per source`: random among unused active sources;
  - otherwise weighted by source `weight`, or uniform if all weights are 0.
- The creature is placed at the source position ± `radius` in x and y. Scale = random in [`scale min`,
  `scale max`] when both > 0. Ground boids snap by a collision ray.
- Boids are ordinary **creature objects** with flock AI state. `flock_render` is empty, so they draw through
  the object path.
- Motion (`boid_update`, A `:1579`): avoidance, alignment, position (min/max radius), target and danger
  forces, plus a Perlin random offset (`random offset scale/period`), from the 92-byte flock definition.
- A still view either shows no boids or a seeded random spawn; the engine has no fixed layout.
  [read A; M names only]

### C4. Weather and rain

- Source: `c_atmosphere_fog_interface::change_pvs` (A `atmosphere.cpp:1001`). Single screen only. For every
  **active** cluster (game PVS: in Sapien the camera cluster's row) whose atmosphere palette entry names a
  skya setting with a `Weather effect`: one looping `effect_new_weather`, attached to the camera, per
  setting. Settings that are no longer active lose their effect.
- Rain under roofs is hidden by the weather occlusion map (`1-h3` D.7).
- sbsp `weather palette` and cluster `weather`: the only reader, `scenario_get_current_from_weather_palette`,
  ignores the index (A `scenario/wind.cpp:165`). `weather polyhedra` has no reader in A.
- To draw weather, a previewer needs the particle system for the setting's effect, centred on the camera.
  [read A]

### C5. Forge

- The scenario gives the built-in map variant (`2-h3` §1.10): its placements plus the `mv … palette` quotas
  and `sandbox budget`.
- A saved variant is the content type **"sandbox.map"** (index 13 of M's file-type table, `0x18010C3F8`). It
  is a BLF file with an **`mvar`** chunk; the chunk handler is M `0x1800E1708` ("map variant"). The game
  receives it in the game options (Sapien validates `map_variant` at options + 6848).
- The variant can delete placements (`can_place_scenario_object`), override their properties and add
  objects. Decoding it is not done here. [read M, S]

### C6. Digest §8 items closed on the way

- Round 1 §11 row 16: instance fade defaults are 36/30 pixels in M (§A4).
- Round 1 §13 item 4: the MCC instance draw-order key (§A4).
- 2-h3 §1.11: what sets the editor predicate (§B1) and the GUI path for `not automatically` placements (§B2).
- Digest §8 "6": Sapien does not show `not automatically` placements by default; one checkbox shows them.

---

## What stays open

| # | Open | What would settle it |
|---|---|---|
| 1 | Middle part of the visible-sky builder (how PVS-visible skies widen `visible sky indices`; the multi-sky bit vector) | T `0x14098F620` lines ~300–900 |
| 2 | The PVS row builder itself (portal-section flood, the one-way/door cluster flags) | T `0x140990FF0`, `0x14098E5A0`. Not needed to draw |
| 3 | Who sets sbsp cluster flags `one way portal` / `door portal` (0 in every kit cluster, yet door rows differ) | T `0x14098E5A0` (asserts `affected_by_one_way_portal && affected_by_door_portal`) |
| 4 | MCC copy of `structure_distance_to_portal` | M callers of `structure_clusters_in_sphere` in the atmosphere code |
| 5 | MCC object collection (`0x180252100`) against A | decompile; only the threading difference was seen |
| 6 | Entry 15 water geometry in MCC | §C2 |
| 7 | Sapien `only visible in editor` handling | S `object_set_hidden` callers |
| 8 | Effects/particles gated by cluster visibility? | A `effects.cpp` submit path |
| 9 | `c_reflection_view` | S/M vtable |
| 10 | Registry persistence of the Sapien object options (defaults read from `.data` only) | S `editor_registry.cpp` users |
