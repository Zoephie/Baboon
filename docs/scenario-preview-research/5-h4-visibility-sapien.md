# Halo 4 (MCC): visibility, what Sapien shows, and features brought back into scope (round 4)

Sources: `midnight_tag_debug.xex` (X, Xbox 360, symbols), `halo4_tag_test.exe` (M, MCC game on tags: the target), `halo2a_tag_test.exe` (A, Halo 2 Anniversary MP, single-function reads only), kit tags under `~/Halo/halo4_mcc/tags` read with the blam-tags Python bindings. Marks: `[read X:addr]`, `[read M:addr]`, `[read A:addr]`, `[asm]` (MCC disassembly or constants, Hex-Rays refuses), `[tag]`, `[inferred]`. Offsets are MCC tag layout (= the 32-bit in-memory layout both builds use, checked against `definitions/halo4_mcc` with a layout calculator that reproduces the declared sizes: `structure_bsp` 1,528, cluster 128, cluster portal 80, instance 408, instance group 44).

M60 = `environments\solo\m60_rescue\m60_rescue` (the kit has no `levels\campaign\…` path; the level is under `environments\solo`), GV = `levels\multi\ca_gore_valley\ca_gore_valley`.

## Short answers

| Question | Answer |
|---|---|
| What decides what is drawn? | **Portal traversal only.** The camera collection is built by flooding from the camera's cluster through `sbsp.cluster portals`, clipping a 2D screen-space hull through each portal (Halo 2/3-style). The zone-set PVS is **not** read by the renderer (only by debug views, game activation, effects and audio). |
| Camera cluster | Point test against the active BSPs' **collision BSP 3D tree** (`resource interface/raw_items/collision bsp[0]`, or `large collision bsp[0]`), BSP index order, first hit; leaf → `sbsp.leaves[leaf].cluster` (1 byte). |
| Camera in no cluster | The world view keeps its last valid cluster; that is used if its BSP is still active, else the first active BSP with the last cluster index clamped to its cluster count. Traversal then runs normally from that cluster. |
| Several BSPs | Clusters joined by **seams** act as one cluster: each seam-connected set has one *root* cluster (lowest active BSP index, lowest cluster index in it); the root's portal list is the union of all members' portals, and every member gets the root's visibility. |
| Loose-tag data | Clusters, portals, leaves, collision BSP, seam identifiers: **populated**. Zone-set PVS: populated but **rebuilt unconditionally at every zone-set load** in the tag builds (6 of M60's 21 are stale anyway). Cluster-to-instance-group data: present but **stale** (covers 635 of GV's 890 own instances, no prefab instances): the prefab merge rebuilds it. `pvs bound object references`: empty; built at BSP load. |
| Doors | A `door` portal is closed (not traversed) unless the nearest door-type or `is portal blocker` machine touching it has a non-zero position. |
| Secondary views | Shadowing dynamic lights run the same portal build from the light (`MidnightLightParfait::CollectShadowOccluders`); MCC also runs it for the rain-occlusion view. No other secondary view in MCC. |
| MCC vs 360 | Same algorithm and limits. MCC: an aspect clamp on the LOD field-of-view scale; no depth-of-field projection regions; MCC's cluster struct is 128 bytes (360: 140, portals at +52); the 360's `c_lights_view` and texture-camera callers are gone. |
| Sapien's default view | Not establishable from these builds: `game_in_editor()` is a stub returning 0 in both, and the editor module is absent. What the shared code does in an editor session is listed in Part B. Default zone set when nothing names one: **zone set 0**. |
| Sampler (C1) | Read fully on 360; MCC matches by constants and call order. Rays hit **instances only**; the hit instance's `lightmapping policy` selects per-pixel (CPU point sample of the three lightmap bitmaps at the interpolated per-instance UV), per-vertex, or single probe. Bipeds and creatures cast 4 rays (P and 3 points on a 0.05·r circle) and reject a disagreeing set. |
| Entry 17 (C2) | No fallback: the vertex shader for (entry, vertex type) is looked up in the `mats` tables and a missing one means nothing is drawn. A missing **pixel** shader (any entry but 2) binds a null pixel shader instead. |
| SSAO / rain (C3) | SSAO: the only reader of the MCC SSAO mode is a debug toggle: never runs. Rain occlusion **does run** in MCC when weather is active (`render_fullscreen_shadow_buffer`), contrary to round 1's scan. |

## Part A — Visibility

### A.1 Data the visibility system reads

| Block (owner, offset) | Fields used | Reader | Loose tags: GV / M60 | If stale or empty |
|---|---|---|---|---|
| `sbsp.leaves` (+132, 1 B) | `cluster` | `scenario_cluster_reference_from_leaf_index` [read X:0x829CEA20] | GV 6,735; M60 14–1,038 per BSP `[tag]` | – |
| Collision BSP: `resource interface (+1416)/raw_resources[0]/raw_items/collision bsp[0]` (or `large collision bsp[0]`) | `bsp3d nodes`, `bsp3d supernodes`, `planes`, `leaves` | `c_collision_bsp_reference::initialize` [read X:0x82DA0538]: small if count==1, else large; `bsp3d_test_point` [read X:0x82A2C488] (super-node walk if super nodes exist) | 1 small, 0 large in every GV and M60 BSP `[tag]` | – |
| `sbsp.cluster portals` (+316, 80 B) | `back cluster` +40, `front cluster` +42, `plane index` +44 (into collision `planes`), `centroid` +48, `bounding radius` +60, `flags` +64, `vertices` +68 (12 B points) | `transform_portal` [read X:0x82AF5000], `traverse_portal` [read X:0x8385F4E8 / A:0x14078A030] | GV 85 (+17 vista), 478 vertices; M60 0–31 per BSP, 16 of 27 BSPs have none `[tag]` | – |
| `sbsp.clusters` (+340, 128 B) | `portals` +40 (short indices), `mesh index` +52, `instance imposter cluster mopp index` +54 (really the index into `cluster to instance group mopps`), `decorator groups` +68, `pvs bound object references` +104 | traversal, `collect_structure_elements_from_regions` [read M:0x14077E3A0], `objects_activation` [read X:0x84A282D8] | GV 36; M60 1–5 per BSP; +54 = cluster index in all `[tag]` | – |
| Portal flags | bit 1 `one-way`, 2 `door`, 3 `no-way`, 4 `one-way-reversed` (bits 0, 5 audio only) | traversal | GV none; M60 `no-way` on 6 portals in 3 BSPs `[tag]` | – |
| `sbsp.seam identifiers` (+96): `cluster mapping` | cluster index, centre | seam closure (`structure_seams_connected_cluster_references_compute`, not read) | 43 identifiers per M60 BSP; GV 1 `[tag]` | – |
| `scenario.structure seams` (`stse`) | seams: planes, points, triangles | same | present for M60 and GV `[tag]` | – |
| `scenario.zone set pvs[zone set.pvs index]` (+232 MCC / +228 360): `structure bsp mask`, `version` (11), `flags` bit 0, `bsp checksums`, `structure bsp pvs[]`: `cluster pvs[c].cluster pvs bit vectors[bsp]`, `cluster pvs doors closed`, `bsp cluster mapings[c]` (`root clusters`, `attached clusters`, `connected clusters`), `portal=>device mapping` | root-cluster lookup (renderer, via `bsp cluster mapings`); PVS rows (game) | `structure_seams_root_cluster_reference_get` [read X:0x82D26A68] | GV 1; M60 21 for 29 zone sets (5 zone sets have none); **6 of M60's 21 have a stale BSP checksum** (zone-set PVS 7, 8, 9, 13, 14, 15) `[tag]` | Rebuilt at every zone-set load, see below |
| `sbsp.cluster to instance group mopps` (+580), `instance group to instance mopps` (+592), `cluster to instance group spheres` (+604), `instance group to instance spheres` (+616, 44 B: `center`, `radius` +12, `cluster count` +16, `flags` +18, `maximum imposter distance` +20, `minimum centrifugal distance from group center` +24, `instance indices` +32) | instance culling | `AddInstanceGroupsToVisibilityViaFrusta` [read M:0x14077D4F0] | GV 36/138/36/138; but the groups name only **635 of 890** own instances and **none of the 2,059 prefab instances**; 255 ungrouped instances carry a non-NONE `group_index` (stale). M60 `05_caves` 133 of 213, `00_peak` 327 of 373 `[tag]` | Rebuilt over the merged instances by the prefab merge (1-h4 §10.3) and their spheres recomputed at BSP connect (`recalculate_instance_group_bounding_spheres`, skipped in the editor) [read X:0x82DEDFC8] |
| `sbsp.instanced geometry instances` (+628, 408 B) | `flags` +54 (bits 11 `cinema only`, 12 `exclude from cinema`, 13 `disallow object lighting samples`), `world bounding sphere` +104/+116, `imposter transition complete distance` +120, `imposter policy` +134 | per-instance fade | populated (runtime `!` fields filled) `[tag]` | – |
| `sbsp.instance imposters` (`iimz`, +652), `instance imposter infos` (+668) | imposter draw | `visibility_instance_fade_or_imposter_r4` [read M:0x14077E0F0] | GV has its `iimz`; 262 `iimz` in the kit `[tag]` | – |
| `sbsp.sky owner cluster`, cluster flag `is the sky` | not read on the visibility path | – | 0 / unset everywhere `[tag]` | – |
| Render geometry `Optional PVS data`, `per mesh subpart visibility` | not read on the paths read here | – | 0 everywhere sampled `[tag]` | – |
| `zone sets[].planar fog visibility` | planar fog only | `planar_fog_build_zone_set_visibility` | GV 1 `[tag]` | rebuilt with the PVS [read X:0x82C4E510] |

**PVS rebuild rule** `[read M:0x140132F80 = scenario_build_zone_set_pvs; X:0x82ECFAB0]`. `ScenarioZoneSetBuildPvsAndFog` [read M:0x14009EAA0] runs on every zone-set activation (BSP init and `scenario_modify_zone_activation_internal`). The function computes a validity flag (version 11, checksum count = BSP count, flag bit 0 clear, each checksum = `sbsp +48`) but in both tag builds every path reaches the rebuild: `scenario_zone_set_pvs_initialize` (resize rows, all bits set when the "empty debug PVS" global is on), `build_zone_set_cluster_mappings` [read X:0x82ED2AE0], `build_zone_set_pvs` [read X:0x82ED0108] unless the empty-PVS global is set, then the checksums are rewritten. So **loose PVS contents never matter in a tags build** `[read]`; a cache build presumably ships the rebuilt rows `[inferred]`.

- `build_zone_set_cluster_mappings`: for every cluster, *connected* = its seam closure, *attached* = directly seam-attached clusters, *root clusters* = one per BSP in the closure, the lowest cluster index of that BSP; written in BSP order.
- `build_zone_set_pvs`: per cluster, `build_pvs_row` [read X:0x82ED0518] floods through portals from the cluster and its seam-connected clusters, clipping portal sections by portal planes (`clip_portal_by_plane`, `clip_portal_to_portals`) and with `build_pvs_can_traverse_portal` [read X:0x82ED1158]: blocked by `no-way`; by `one-way` when leaving through the back cluster, `one-way-reversed` through the front; `door` portals blocked only in the doors-closed pass. Two rows per cluster (doors open / closed), then `commute_pvs` makes them symmetric. Not needed by the renderer.

**Interaction with the merges.** The prefab merge appends instances and must rebuild the instance-group spheres and mopps (the loose ones are stale even for own instances); `add_instance_to_clusters` (M 0x140154F40) is its per-instance cluster attach. `structure_meta` objects are ordinary placements and reach visibility through the object path (A.4). Neither merge touches clusters, portals or leaves.

### A.2 Where the camera is

`c_player_view::compute_visibility` [read X:0x829D5248 / M:0x1408B57F0] → `c_world_view::get_starting_cluster` [read X:0x829CE878] → `scenario_cluster_reference_from_point` [read X:0x829CEAA8]:

1. For BSP i = 0…31 that is active and not stubbed: `bsp3d_test_point(collision bsp of i, P)` [read X:0x82AF7790, 0x82C47220]; first non-NONE leaf wins (BSP index order, so overlapping BSPs resolve to the lower index).
2. `cluster = sbsp[i].leaves[leaf].cluster`; reference = (bsp i, cluster).
3. Valid → stored in the world view (+2 bsp, +3 cluster) and the "outside" byte (+0) cleared.
4. Invalid → "outside" byte set; bsp = stored bsp if it is still in `GetActiveStructureBspMask()`, else the first active BSP; cluster = `pin(stored cluster, 0, clusters.count − 1)`. A fresh view starts with stored = (−1, 0), giving cluster 0 of the first active BSP.

What is then drawn when outside: the normal portal build from that cluster. The seed hull is the full projection, so that cluster always draws; its portals still go through the facing test with the real camera position, so portals the camera is on the wrong side of are rejected `[read]`. MCC: same structure; the cluster choice happens in `sub_140849930` before `render_visibility_camera_collection_compute` (M 0x1408B2900) `[read M]`.

### A.3 The per-frame build

`render_visibility_camera_collection_compute` [read X:0x829B6140 / M:0x1408B2900] → `c_visibility_collection::compute` [read X:0x82B62A68 / M:0x140495660], one projection, radius 1024.

**Shape** (`prepare_collection_for_build` [read X:0x82B7EF70], inlined in MCC): with the debug globals `debug_pvs` / `render_debug_full_bsp` (off) and collection type 0 → PVS region (debug only). Otherwise shape = 1 (sphere: everything within the radius, `setup_sphere_region` M 0x140496260) when there are no projections or `radius < 3` without input flag 0x10; else **0 = portal projections**. The camera always takes shape 0.

**Region build** `visibility_build_region_from_projections` [read X:0x82B4EC80 / M:0x140758D70]. Per projection (≤ 6):

1. Seed: working portal 0 for the camera's **root** cluster (`structure_context +96[cluster]`), hull = the projection's convex hull (`projection +516`, count `+512`), bounds = `projection +252` [read X:0x8385FA90].
2. Breadth-first queue (`build_working_portal_stack_traverse_portals` [read X:0x8385EF60; M:0x140756530 asm-matched]). For each dequeued working portal, iterate the portals of its root cluster's whole seam set (`c_cluster_portal_iterator`); the far side is the portal's other cluster mapped to its root; skip if it is the same root.
3. **Transform** (`s_transformed_portal_cache::transform_portal` [read X:0x82AF5000], cached per (bsp, portal), ≤ 512): portal vertices (≤ 128) to view space, clipped by the near plane at 1/128 (`plane3d_clip_polygon`), plane from the collision BSP `planes[plane index]`. Facing (`compute_portal_facing` [read X:0x82AFAA48]), with d = signed distance of the camera to the plane:
   - |d| ≤ 1/64 → 3 if the camera's projection onto the plane lies inside the portal polygon (`projection_origin_in_portal`, tolerance 1e-4) or any clipped points remain, else 0;
   - else, if no clipped points → 0; if fewer than 3 → 3; else d ≥ 0 → 2, d < 0 → 1.
   - Facing 3 with the camera inside the portal: the hull becomes the whole projection hull and the near depth min(depth, 1/64); facing 3 otherwise: bounds grown by 1/256 and the hull = that rectangle.
   - If the projection has a far clip (`+132`) and the portal's nearest depth exceeds `+136`: facing 0.
4. **Traverse** `traverse_portal` [read X:0x8385F4E8 / A:0x14078A030] (`above` = current cluster is the portal's front cluster):
   - `no-way` and not `door` → stop;
   - facing 1: pass if not above and not `one-way`; facing 2: pass if above and not `one-way-reversed`; facing 3: pass if neither one-way flag, or `one-way` and above, or `one-way-reversed` and not above; facing 0: stop;
   - the portal's 2D bounds must intersect the current working portal's bounds;
   - the same (bsp, portal) must not already be on this working portal's parent chain (`search_working_portal_parents`);
   - the portal must be active (`portal_activation_portal_is_active`, A.3 doors);
   - clip the current hull against the portal hull (`portal_hulls_intersect`; in A, a failed clip falls back to the parent hull and fewer than 3 points rejects); on success mark the portal visible, push a working portal (cluster = far root, hull, bounds = hull bounds, depth range from the transform) and enqueue it.
5. Limits: working-portal stack 256, queue 256, transformed portals 512, 2D point pool 5,120 (128 reserved per portal); overflow is logged and that branch is dropped. **No depth limit** otherwise.
6. **Merge** [read X:0x8385FD10 / M:0x140755A10]: two working portals into the same cluster merge when `area(union of bounds) < (area₁ + area₂) × 1.5` (`visibility_merge_fudge_factor`, X 1.5; M 1.5 at 0x14234CE80 `[asm]`).
7. **Region** [read X:0x83860008, 0x838605C8 / M:0x140754E40]: ≤ 75 region clusters, ≤ 256 volumes (368 B). Each unmerged working portal becomes one `visibility_volume` built from its **2D bounds rectangle** (not the hull) and the projection (`visibility_volume_build`, 6 planes); each region cluster keeps one volume range per projection. The volume is copied to every seam-connected member of the root cluster. Region clusters are sorted by cluster index.

**Doors** [read X:0x82DD1660, 0x82DD1848]: on BSP init all portals are set active; then for every portal flagged `door`, each object in either neighbouring cluster's collision-hierarchy list is tested; machines (type 7) whose machine type is `door` (0) or whose flags have `is portal blocker` (bit 3), whose bounding sphere reaches the portal centroid within `bounding radius + r` and passes `sphere_intersects_cluster_portal`, compete; the nearest by centroid distance owns the portal. Owned portals are set inactive, then active again if the machine's current position (MachineInstance float +1160 on 360) is non-zero. Owners are re-evaluated after load and as machines move. So a door at rest closed blocks the view; at rest open does not.

**Secondary views.** M callers of `c_visibility_collection::compute` [read M]: the camera; `MidnightLightParfait::CollectShadowOccluders` (M 0x1408DBD80: type 1, flags 0xC0|0x12, the light's projections, radius = the light's) — a shadowing light runs the portal build from its own cluster; `c_rain_occlusion_view__compute_visibility_r4` (M 0x1408D6D30: flags 0x10, one projection). On 360 also `c_lights_view::compute_visibility` and `c_texture_camera_view::compute_visibility`; neither has an MCC counterpart found. Object shadows (stage 9) do not run a visibility build.

### A.4 What the result gates

| Thing | Rule | Ref |
|---|---|---|
| Cluster parts | Every region cluster with a valid `mesh index` (+52 < mesh count) goes into the visible-cluster list and the frame bit vector; drawn by `render_cluster` (1-h4 §2.1). No per-part test. | [read M:0x14077E3A0] |
| Instances | Only if `sbsp.flags` bit 0 `has instance groups` and cluster +54 ≠ −1. Shape 0: per volume of that cluster, a Havok MOPP query of `cluster to instance group mopps[+54]` against the volume's 6 planes returns groups fully inside and partially inside. Per group, unless already marked: d = |camera − group centre|; if d > throttle × `maximum imposter distance` + `minimum centrifugal distance` (or the group's occlusion query says hidden) and the BSP has an `iimz`, the **whole group draws as its imposter**; else a fully-inside group adds all members, a partial group of > 1 member queries `instance group to instance mopps[group]` for the members inside. Shapes 1/2 add every group. | [read M:0x14077D4F0, 0x14077D410] |
| Per instance (group ≤ 32 members) | Skip `cinema only` outside a cinematic and `exclude from cinema` inside. Fade: T = `imposter transition complete distance` × throttle × view LOD scale; band b = min(0.15·T, 3) + 1e-4; alpha = 1 below T − b, linear to 0 at T. When alpha < 1: policy 5 `rainbow box` keeps the geometry; an instance with no imposter entry is **culled**; otherwise, with an `iimz`, it moves to the imposter/fade list (stippled cross-fade) and leaves the geometry list; without an `iimz` it stays geometry. | [read M:0x14077E7D0, 0x14077E0F0, 0x140495D10] |
| Objects | Objects live in per-cluster collision-hierarchy lists: an object is attached to every cluster whose leaves its AABB reaches (walk of the collision BSP super-node tree, seam-attached clusters added), refreshed on move. Per region cluster, each object's bounding sphere × `g_visibility_bounding_sphere_scale` is tested against **that cluster's volumes** (`sphere_visible_through_portals`); an object visible only through its shadow is still added (single window). Max 1,024. | [read X:0x82B139C8, 0x82B13D50, 0x82A90828, 0x8329B440, 0x8329C608] |
| Sky | The sky object of `structure bsps[camera cluster's BSP].default sky` is added outside the cluster loop (no portal test). | [read X:0x82B139C8] |
| Lights | Same collision-hierarchy lists; `light_theoretically_produces_light`, priority/fade at 2 × the view's LOD scale, then sphere vs the cluster's volumes (shape 0), or in-sphere (shape 1). Max 800. | [read X:0x82AD1680] |
| Decorators | `render_decorators` walks the region clusters' `decorator groups`, distance-tests each group and sphere-tests it against the region volumes. | [read X:0x82A9ADF0, partly] |
| Water | Visible clusters' meshes (1-h4 §8). | 1-h4 |
| Effects | Not by portals: an effect is visible when its location's cluster is in the **game PVS** (`scenario_location_potentially_visible[_local]`, the players' combined PVS row); a non-looping effect that becomes visible is deleted. | [read X:0x82F150F0] |
| Decals, light cones, flares | Not read this round. | – |
| Atmosphere, camera fx, cubemaps | Camera cluster (1-h4 §5, §7). | 1-h4 |

### A.5 Several BSPs

All BSPs of the zone set are active together; region building runs over the union. Cross-BSP visibility exists only through seams: `structure_context_build` [read X:0x82D9A098] maps every cluster to its root (`structure_seams_root_cluster_reference_get`: the first entry of `bsp cluster mapings[c].root clusters` whose BSP is active); `scenario_portal_context_build` [read X:0x82D9A500] gives each root a portal list made of every seam member's portals (≤ 2,048 lists, 8,192 entries). M60 zone sets have 1–3 BSPs, most with one cluster and no portals, so a typical M60 view draws every cluster of the set `[tag + inferred]`; GV's two BSPs join through 6 seam cluster mappings each `[tag]`.

### A.6 Culls layered on top

Instance fade and group imposters: A.4 (new). Object fade/LOD: 2-h4 §12. Imposter shaders: 1-h4 §2.3. Distance cut of lights: `light_calculate_priority_and_fade` (not read). Occlusion queries (`visibility_enable_occlusion` = 1 on 360) can veto groups and objects that were occluded last frame; a still preview can ignore them `[inferred]`.

### A.7 MCC against the 360 build

| Item | 360 | MCC |
|---|---|---|
| Algorithm, limits, merge factor | as A.3 | identical (constants 256, 75, 368, 510, 560, 1.5 `[asm]`) |
| LOD fov scale | `rasterizer_camera_get_fov_scale()` | multiplied by min(1, 1.3613569 / fov) for some display modes `[read M:0x140495660]` |
| Depth-of-field projection regions | computed | absent |
| Cluster struct | 140 B, portals +52 | 128 B, portals +40, mesh index +52 |
| Secondary views | lights view, texture camera, rain occlusion, shadow occluders | shadow occluders, rain occlusion |

### A.8 What the previewer's engine must provide

| Query | Reads |
|---|---|
| `bsp3d_test_point(bsp, P) → leaf` | collision BSP `bsp3d nodes`/`supernodes`/`planes` |
| `cluster_of(P)` | leaf → `leaves[].cluster`; BSP order; last-valid fallback |
| `seam_sets(zone set)` → root per cluster | `stse` + `seam identifiers[].cluster mapping` (or, simpler, the zone-set PVS `bsp cluster mapings`, rebuilt by the same rule) |
| `portal_list(root)` | union of members' `clusters[].portals` → `cluster portals` |
| `transform_portal` | portal `vertices`, collision `planes[plane index]`, camera |
| hull clip, rectangle, volume build | 2D convex polygon intersection; 6-plane volumes from rectangles |
| `door_active(portal)` | placed machines' types, flags, spheres, positions |
| `instance_groups(cluster)` | rebuilt groups (sphere tests can replace MOPP queries `[inferred]`) |
| `object_clusters(object)` | object AABB vs leaves (or cluster bounds as a superset `[inferred]`) |

## Part B — What Sapien shows

**Method and limit.** Both builds compile the shared engine with `game_in_editor()` as a function returning 0 (X 0x82BDE4F0; in M the call target is a folded "return 0" stub, M 0x14006FE10, 769 callers, so it cannot be named) and the editor module stubbed (`editor_should_render_object` → 1, `editor_should_render_transparent_geometry` → 0, `editor_switch_zone_set` → `scenario_switch_zone_set`). The 76 callers of `game_in_editor` show what the shared code does differently in an editor; what Sapien's own module does (its object creation, its overlays, its initial zone set) is **not in either binary**.

### B.1 Zone set on opening

- Game: `main_game_start` [read X:0x82FCB980] takes the zone set named by the game options' string (`scenario_zone_set_index_from_string`, case-insensitive), **0 if none matches**, then `scenario_activate_initial_zone_set` → `scenario_switch_zone_set`.
- Editor: `main_game_launch_default` only warns "editor did not specify a level to load"; `main_game_reset_map` keeps the current zone-set name across a reset; switching goes through `editor_switch_zone_set` = `scenario_switch_zone_set` [read X:0x82BB8018, 0x82FC8078, 0x82CC19F0]. Which zone set Sapien opens first is decided in Sapien's module (unknown); the shared default is zone set 0: M60 `peak` (BSPs 0, 1, 22), GV `mp` (both).
- `scenario_do_not_attach_unused_designer_zone_resources` is false in the editor: all designer zones' resources are attached [read X:0x82C4E818].

### B.2 Placements

| Rule | Game | Editor (shared code) | Ref |
|---|---|---|---|
| `pvs bound` (flag 10) | Excluded from global and zone-set creation; created when a cluster listing it in `pvs bound object references` becomes active (`object_placement_initialize_pvs_bound_objects`), deleted on deactivation | **Treated as ordinary**: created globally (with `startup`) or with the zone set; no PVS-bound init; never deleted on deactivation | [read X:0x84A61950, 0x84A63858, 0x84A5E790, 0x84A2A120] |
| `not automatically` (0) | Never created by placement | Same in the shared code; Sapien's own module may place them (unknown) | [read X:0x84A630A8] |
| `startup` (11) | global when not `not automatically` (and not `pvs bound`) | global, `pvs bound` ignored | [read X:0x84A63858] |
| Campaign engine filter | `requires_scenario_object` per engine | always true; `requires_unplaced_object` true | [read X:0x8388DEA0, 0x8388DF10] |
| Multiplayer properties | with a game variant: symmetric/asymmetric, game-engine flags, `hide unless megalo required` asks the engine, shortcuts/grenades/equipment/powerups/turrets switches | no variant: **all allowed** (the megalo test is skipped in the editor even with a variant) | [read X:0x84A5FA08] |
| Map-variant gate | `c_map_variant::can_place_scenario_object` when MP and the engine runs | same | [read X:0x84A61950] |
| Per-type rule | 16 types, bsp policy (`default` → mobile mask 0x380F types use origin + geometric test) | same | [read X:0x84A639A8]; 2-h4 §1 |
| Campaign PVS activation | objects in newly activated clusters created | skipped (editor or MP) | [read X:0x84A282D8] |
| Startup scripts | run | **not run** (`g_run_game_scripts = !game_in_editor()`) | [read X:0x8330D098] |
| AI, flocks, ordnance | game | not traced for the editor | – |

Editor-only definitions: `object` flag 14 `non physical in map editor` and multiplayer flag `only visible in editor` refer to the Forge map editor (2-h4 §1.7), not Sapien `[inferred from names]`.

### B.3 World differences in an editor

- **Object lightmaps off**: `render_model_definition::GetLightmapAvailability` returns false in the editor, so the 147 lightmapped render models fall back to probe lighting [read X:0x82A82118].
- **Decorators not built from the scenario, instance-imposter resources not built, instance-group spheres not recomputed** at BSP connect in the editor [read X:0x82DEDFC8]; Sapien presumably draws decorators through its own editor (unknown).
- Decal ring buffer +3,333 entries in the editor [read X:0x830B4E78].
- Game PVS in the editor = the first output user's camera cluster row only [read X:0x82DB89F8].
- No render-setting defaults found in the shared code.

### B.4 Editor-only overlays (list only)

`editor_render_debug` (stub), multiplayer object boundaries (`game_engine_render_all_multiplayer_object_boundaries`, gated on the transparent-geometry stub), `scenario_zones_render_debug`, portal/visibility debug (`render_debug_visibility_render`, `render_visible_portals`), PVS debug, decorator spheres. Sapien's own selection and marker overlays are not in these builds.

## Part C — Features brought back into scope

### C.1 The surface sampler

`c_geometry_sampler::sample` [read X:0x8338D1C0 whole; M:0x1404F4660 `[asm]`: same constants 2.094333, 0x80, 0x200, 0x2000, element sizes 268/376/92/36/80, same 83-call order, the thresholds below at M 0x14232A15C–168, the enable byte M 0x14232A158 = 1].

1. Clear the sample; if the object uses accurate sun behaviour, sun half = 1. No `scenario.new lightmaps` → default probe sample, outcome 1.
2. **Extra rays** (`render_debug_enable_extra_sampling` = 1 in both): objects of type 0 (biped) or 11 (creature) cast 4 rays: P, and 3 points at 0.05 × bounding radius from P along the object's forward vector (z zeroed, normalised), rotated by 120° each. All other objects cast 1.
3. Standing on a lightmapped carrier: copy the carrier's sample and its nearest object-space air probe (2-h4 §2.3).
4. `geometry_test_vector` [read X:0x82AFAD18]: Havok ray casts of the given length; per ray: hit an object → use that object's valid sample (outcome 0, or 2 if it has none); hit structure → `geometry_test_collision_result` [read X:0x82B07138]. **Only instanced geometry gives a sample**: a structure hit without an instance yields outcome 2/3 (invalid). The last-hit ray that produced data wins.
5. For an instance hit, by the instance's `lightmapping policy` (+133):
   - 0 `per-pixel shared`: needs `render geometry.per_instance_lightmap_texcoords[instance]` with a vertex buffer → kind 1; the lightmap UV is barycentric-interpolated from that buffer (16-bit normalised) on the hit triangle;
   - 1 `per-vertex`, 5 `per-vertex ao`: `Lbsp.instances[i]` (36 B at `Lbsp +200`) dword +12 (per-vertex offset) ≠ −1 → kind 3, or 4 when short +2 ≠ 0 (probe index short +4); colours by `ScenarioLightmapBspDataPointSamplePerVertex` from the triangle's three vertex indices and barycentrics, scaled by `Lbsp +28/+32` (not read);
   - 2 `single-probe`: short +4 ≠ −1 → kind 5, the dual vMF = `Lbsp.probes[idx]` (92 B at `Lbsp +212`) first 16 halves;
   - 3 `exclude`, 4 `per-pixel ao`: **no sample**.
   Position, normal and UV are interpolated barycentrically (`geometry_test_triangle` [read X:0x829924E0]).
6. Lightmap missing, BSP lightmap type 1, or `Lbsp.flags` bit 7 → default lighting, up = world up, albedo 1 (outcome 4). No instance and no cluster → default sample (outcome 5).
7. Kind 1: `sample_lightprobe_textures` → `scenario_lightmap_point_sample` [read X:0x82AFB328] reads **one texel at mip 0** (`bitmap_group_2d_get_real_pixel`, nearest) of the direction array (3 layers, `Lbsp +76`), colour array (2 layers, `+60`), analytic (1 layer, `+92`); requires those layer counts, else default lighting. Lobe directions = channel × 2 − 1 (two vectors from the three direction layers), each lobe's 4th component = sqrt(max(0, 1 − |d|²)); lobe colours = colour-layer RGB × e^(−6.238325·a) = 512^(−a) (a = that layer's alpha) × global and per-BSP direct/indirect scale × `Lbsp +20` / `+24`; analytic = analytic texel × analytic scale, `w` = 1. The exact channel-to-component assignment is in the decompile but not untangled here.
8. Choice among rays (`SetVMFOrKeepOldVMF` [read X:0x829B2200], inlined in M): brightest ray by summed lobe brightness among those not on an instance with flag bit 13 `disallow object lighting samples`; if any ray differs from it by lobe-direction dot < 0.99, relative intensity > 0.15, analytic difference > 0.1, or is disallowed → keep the object's previous vMF if it has one, else take the brightest; otherwise take ray 0.
9. `SetSampleFromVMF` [read X:0x829B2818]: each lobe passes `s_vmf_light::RebalanceSH(lobe, surface normal, 0.2)` (not read); +256 = sum of the two lobes' max energies.
10. Sun: if the sample is in the sun BSP and `Lbsp.flags` bit 13 → `SampleSunlightShadowAccurately` (not read); else sun half = −1 (ask the occlusion query) or 1. Then `SetAnalyticLightInfoFromTestResults` (not read).

Still unread for a port: `RebalanceSH`, `ScenarioLightmapBspDataPointSamplePerVertex`, `SampleSunlightShadowAccurately`, `SetAnalyticLightInfoFromTestResults`, the direction-channel mapping.

### C.2 Structure with no valid lightmap (entry 17)

`material_setup_for_draw_r4` (M 0x1408CBA40, round 1's `sub_1408CBA40`) [read M]: entry 3 (?) goes straight to the shader bind; entry 1 becomes 22 when the material postprocess flag `+122` bit 1 is set; then blend state from the postprocess. `material_set_shaders_for_entry_point_r4` (M 0x1408CA980) [read M]: the vertex shader = `mats.entry points[entry].vertex types[vertex type]` (M 0x140880950) — **no fallback**: none → returns false → part not drawn. The pixel shader = `mats.pixel entry[entry]` (M 0x140880900); if it is missing and the entry is not 2, a **null pixel shader** is bound and the material constants are skipped (the part writes depth/stencil only). So entry 17 parts draw nothing in the lit pass unless their `mats` has an entry-17 vertex shader. Round 1's other question (whether a load step rewrites the mesh `lighting policy`) is still unread.

### C.3 SSAO, cloud shadows, rain, planar fog, wetness

| Feature | Finding | Method |
|---|---|---|
| SSAO | Never runs. The SSAO mode variable (M 0x145538498) has two references, both in a debug toggle that cycles FORCE OFF / DEFAULT (MIDNIGHT unreachable: `& 0x80000001`). | xrefs `[asm]` |
| Cloud shadows | As 2-h4 §3.4 (not re-read). | – |
| Rain | **Runs when weather is active**: `c_player_view::render_fullscreen_shadow_buffer` (M 0x1408B8210) calls `c_rain_occlusion_view__render_r4` (M 0x1408D7050) when byte M 0x1454FFC60 is set (no static writer; set through a global table, probably the `render_weather` debug global `[inferred]`) and float M 0x145560844 > 0 (read by two small accessors M 0x140891160/170, a weather amount `[inferred]`); it computes a portal visibility from a camera 160 wu above the view (`+160.0`) and renders occluders, optionally as normal geometry. Rain particles are `rain_definition` particle systems. Settles round 1's [scan]: not dead. | call chain [read M] |
| Planar fog | Code present (`planar_fog.cpp`, `render_planar_fog` global, zone-set visibility rebuilt with the PVS); per-frame draw not traced this round. | strings [read M] |
| Wetness | Only the `scenario_wetness_bsp_data` definition found; no renderer reference traced. | strings |

### C.4 Object shadow bodies in MCC

Not read this round (MCC entry: `render_fullscreen_shadow_buffer` → `c_lightmap_shadows_view__render_floating_shadows`).

### C.5 Imposters

Data: `sbsp.instance imposters` (`iimz`), `instance imposter infos` (index-aligned with instances: `imposter policy`, `transition distance`), instance `imposter policy`, `imposter transition complete distance`, `imposter brightness`; group `maximum imposter distance`, `minimum centrifugal distance`, `minimum imposter distance squared`; `model.imposter model` for objects (2-h4 §12). Choice: A.4 (group imposter beyond throttle × max distance + centrifugal distance; per-instance cross-fade over the last min(15 %, 3 wu) of the transition distance; `rainbow box` keeps geometry). Draw: imposter lists drawn by explicit 116/117 (1-h4 §2.3) and the `io_fade` stipple list (1-h4 §2.1). BSP connect builds the imposter resources outside the editor [read X:0x82DEDFC8].

### C.6 Flocks

`flocks_initialize_for_new_structure_bsp` [read X:0x86097190]: for each `scenario.flocks` element whose BSP index (+6) is in the newly active BSPs, each source's cluster is found; unless `not initially created` (bit 0) the flock is placed (`flock_place` [read X:0x86097418]): a creature palette entry (or the big-battle palette with bit 7) must be valid; boids are `creature` objects created over time by the flock update (`flock_create_creature`), so a still view shows **none at t = 0** `[inferred from the spawn path]`. Flags: `flock initially perched`/`stopped`, `one creature per source`.

### C.7 Forge

Covered by 2-h4 §1.7 / §2.8; nothing new read. The map variant is a `c_map_variant` held by the game engine (`game_engine_get_runtime_map_variant`), loaded from a saved variant (`global_preferences_get_mapeditor_map_variant` on 360) or built from the scenario's `map variant palettes`; placement is gated by `c_map_variant::can_place_scenario_object` (B.2).

### C.8 Halo 2 Anniversary (A.2–A.4)

| Item | A |
|---|---|
| A.3 traversal | **Same as Halo 4**: `traverse_portal` [read A:0x14078A030] has the identical flag, facing, rectangle, parent-chain, door and hull rules (plus the hull-clip fallback to the parent hull, ≥ 3 points); the traversal caller's callee set matches M's. |
| A.4 structure collection | **Same**: `collect_structure_elements_from_regions` [read A:0x140775530] is instruction-equivalent to M (same offsets 340/128, +52, +54, +616, flag 0x100156 bit 2, frustum vs all-groups split). |
| A.2 camera cluster | Not read in A. |

## What stays open

| Item | What would settle it |
|---|---|
| Sapien's own behaviour (initial zone set, `not automatically` objects, decorator drawing, overlays) | A Sapien binary for Halo 4; none exists in these sources |
| Seam closure detail (`structure_seams_connected_cluster_references_compute`) | Read it (360) |
| Direction-channel mapping, `RebalanceSH`, per-vertex sample, accurate sun, analytic info | Read the four 360 functions named in C.1 |
| Whether a load step rewrites an un-lightmapped mesh's lighting policy; whether kit `mats` have entry-17 vertex shaders | Read the BSP postprocess; dump `mats` entry tables |
| Rain gate defaults (byte M 0x1454FFC60, float M 0x145560844) | Find the global-table entry that points at them |
| Planar fog and wetness per-frame use; object shadow bodies in MCC; decals/flares/cones gating | Trace from `c_player_view::render` |
| H2A camera-cluster path | One more single-function read |

## Incidents and database state

No IDA incident. Renamed in `halo4_tag_test` (saved): `visibility_build_region_from_projections` 0x140758D70, `build_working_portal_stack_traverse_portals` 0x140756530, `…_traverse_portal` 0x140755FA0, `…_merge_working_portals` 0x140755A10, `…_add_working_portal_to_region` 0x140754E40, `visibility_build_region_from_pvs` 0x140759160, `c_visibility_collection__collect_structure_elements_from_regions` 0x14077E3A0, `…__AddInstanceGroupsToVisibilityViaFrusta` 0x14077D4F0, `…__AddAllInstanceGroupsToVisibility` 0x14077D410, `…__setup_sphere_region` 0x140496260, `scenario_build_zone_set_pvs` 0x140132F80, `ScenarioZoneSetBuildPvsAndFog` 0x14009EAA0, and with an `_r4` suffix where the name is mine: `c_rain_occlusion_view__render_r4` 0x1408D7050, `c_rain_occlusion_view__compute_visibility_r4` 0x1408D6D30, `visibility_add_instance_group_members_r4` 0x14077E7D0, `visibility_instance_fade_or_imposter_r4` 0x14077E0F0, `material_set_shaders_for_entry_point_r4` 0x1408CA980, `material_setup_for_draw_r4` 0x1408CBA40 (round 1 cites it as `sub_1408CBA40`). The 360 and H2A databases were closed without saving (nothing renamed). Scratch: `/private/tmp/claude-501/s/356252300144/scratchpad/r4-h4/` (decompiles, `m60_counts.json`, `gv_counts.json`, the layout and count scripts).
