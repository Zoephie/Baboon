# Round 2 — Halo 4 (MCC): what stands in a level

Placed objects, how an object is lit and shadowed inside a level, the sky
object, decorators, decals, lights, effects, and what a static preview of a
shipped map would and would not show. Builds on `1-h4-level.md` (round 1: the
level itself); nothing there is repeated except where this round corrects it.

## Sources and conventions

| Mark | Meaning |
| --- | --- |
| `X 0x…` | Xbox 360 debug build, `midnight_tag_debug.xex.i64` (full symbols). Used to find and name. |
| `M 0x…` | MCC build, `halo4_tag_test.exe.i64`. **The behaviour that counts.** |
| `[read]` | Decompiled (or, where Hex-Rays refuses, disassembled); function and address given for each database checked. `[read X]` = 360 only, not confirmed in MCC. |
| `[tag]` | Seen in a kit tag (`~/Halo/halo4_mcc/tags`); tag and field given. |
| `[source]` | HLSL embedded in the kit's `material_shader` tags (round-1 extraction). |
| `[inferred]` | Not read; reasoned from the above. |

- Tag offsets are **MCC** offsets (= on-disk), field names from
  `definitions/halo4_mcc/*.json`. The 360 structs are older and differ.
- Object type numbers (MCC `object.runtime object type`, confirmed by type
  masks in the functions read): 0 biped · 1 vehicle · 2 weapon · 3 equipment ·
  4 terminal · 5 projectile · 6 scenery · 7 machine · 8 control · 9 dispenser ·
  10 sound scenery · 11 crate · 12 creature · 13 giant · 14 effect scenery ·
  15 spawner.
- **Division of labour.** §§2–5 (object lighting, shadows, sky, reflections)
  were read first-hand. §1, §11, §13 (placement, AI, devices), §§6–7
  (decorators, decals), §8 and §10 (lights, effects), §9, §12 and the
  SSAO / cloud-shadow re-check in §3.4, and §14 (kit data) were produced by
  five helper agents working in the same two databases under the same rules;
  their text is carried with light editing and was **not re-derived**. One
  rule per helper was spot-checked first-hand in MCC and agreed (the
  global-placement predicate, the packed decorator placement, the
  Dynamic-only light test, the cluster-data dirty test; for the kit census,
  the placement totals, air-probe counts and object-lightmap counts were
  reproduced independently). Counts are quoted with the set they were taken
  over.
- MCC functions identified this round were named in the MCC database (see the
  appendix); no function was undefined, redefined or retyped. Several MCC
  functions do not decompile ("function frame is wrong"); for those the 360
  twin was read and the MCC call order / constants checked in disassembly —
  each case is marked.

## 0. What matters most

1. **An object in a level is lit from a 268-byte "geometry sample" cached per
   object**, refreshed by a rule that prefers, in order: the air probe the
   placement names, air probes near the object (for probe-only objects), a
   ray cast to the nearest lightmapped surface, then air probes again (§2.3).
   **Air probes are in the lightmap tag** (`Lbsp.airprobes`, +1000), blended
   6-nearest by 1/d³ (§2.4). No per-object probe block keyed by placement
   exists.
2. The sample becomes exactly the constants the previewer already fills:
   `ps_model_vmf_lighting[4]`, `ps_model_sh_lighting[8]`, the floating-sun
   triple, the analytic-light quintuple and three bools (§2.6). The entry
   point stays **`static_probe`** for every ordinary object; only objects
   whose render model carries its own valid `Lbsp` draw with
   `static_per_pixel_object` / `static_per_vertex_object` / the `_ao` pair,
   and Forge pieces with `static_per_pixel_forge` (§2.7).
3. **Scenery does not cast an object shadow by default**; bipeds and vehicles
   do, weapons and crates get the cheap blob (§3.1).
4. **The sky is drawn by the ordinary object loop with no state of its own**:
   albedo pass with depth test and write at its real distance, then the
   lighting pass, then its transparents (§4).
5. Every reflection on an object is the material's own `reflection_map`
   bitmap (§5).
6. **Placement** (§1): two passes over the merged scenario, object type 0…15
   then block order — `startup` placements at map load, the rest at each
   zone-set activation for the BSPs they can attach to (a field that is 0 in
   loose tags and computed at load). `not automatically` placements, AI
   (0 of 540 campaign squads are `initially placed`) and anything scripted do
   not exist at load. There are no difficulty bits.
7. **Two things a previewer must rebuild that round 1 did not list**: each
   BSP's `structure_meta` is merged into the scenario at load — its objects
   (doors…), marker effects, lens flares, light cones and air probes (§1.5,
   §8.6); and `scenario cluster data` is matched to clusters **by nearest
   centroid** when stale, which it is for 260 of 280 kit BSP rows (§9).
8. **Multiplayer** (§1.7): placements whose definition is in `map variant
   palettes` are created through the default map variant; most are game-mode
   markers hidden unless a variant asks for them. Forge pieces are not in
   the tags at all (palettes only; shipped Forge maps are variant files).
9. **Decorators** (§6) are rebuilt from scenario placements at every BSP
   connect: cluster by collision-BSP leaf, a 3-level grid of blocks per
   (set, cluster), 16-byte packed instances, light sampled from the lightmap
   by ten rays per placement.
10. **Decals** (§7) are projected onto *collision* triangles on the first
    frame; **lights** (§8): only `stli` instances in `Dynamic` mode exist at
    runtime (about 4 % of the kit's), drawn by the same screen-space pass as
    object lights; **objects have no distance mesh LOD** (§12) — only a
    stencil-stipple fade, an imposter swap and a cut at 100 radii by default.
11. SSAO and cloud shadows are confirmed not drawn, in either build (§3.4).

## 1. Placement → object creation

*Helper-derived (see "Division of labour"); the global-placement predicate (§1.2) was spot-checked first-hand in MCC.* Here `[read]` = both builds, `[read X]` / `[read M]` = one; the common placement head (first 184 bytes) is identical in both builds.
In `M`, `game_in_editor()` and `game_is_predicted()` are the stub 0x14006FE10 (`return 0`).
`e_game_mode` `[read X]`: 1 campaign, 2 survival, 3 firefight (Spartan Ops), 4 multiplayer, 5 UI shell.

### 1.1 Who walks the scenario, and when

| When | Function | Does |
| --- | --- | --- |
| scenario postprocess (every loose-tag load) | `Scenario::MergeStructureMetadata` X 0x82E69EB8 → `StructureMetadata::CopyDataToScenario` X 0x82D85898 / M 0x1401622B0 `[read]` | turns each BSP's `smet` objects into scenario placements (§1.5) |
| map load | `game_create_objects` X 0x82DAF408 / M 0x14013C000 → `object_placement_create_global_objects(mode, false)` X 0x84A61720 / M 0x140E297B0 `[read]` | "global" placements (§1.2) |
| each zone-set activation | `object_placement_initialize_for_new_structure_bsp` X 0x84A5E790 / M 0x140E2AC90 → `…initialize_pvs_bound_objects` X 0x84A65460 / M 0x140E2ACF0, then `object_placement_create_active_zone_set_objects(1)` X 0x84A61950 / M 0x140E290E0 `[read]` (M will not decompile, "function frame is wrong"; read as disassembly) | skies, then per-BSP placements. Mode 2 (cinematic suppressing BSP objects) creates skies only |
| map load | `game_create_ai` M 0x14013BF00 → `ai_place(mode)` X 0x860C73D0 / M 0x14159E9A0 `[read]` | §11 |
| MP map / round start | `c_map_variant::rebuild_from_scenario`, `create_all_objects` | §1.7 |

Both passes loop **`for type in 0..15` (enum order), `for index in block order`**, skipping types without a
placement or palette block, and end with `scenario_objects_synchronize_parent_placement` (§1.4). Table from
`object_type_definitions[16]` M 0x1425DB420 (+22 placement offset, +24 palette offset, +26 element size;
`*_place` = chain slot +112) `[read M data]`.

| # | Type (group) | Placements: offset / size | Palette (16-byte tag ref) | `*_place` X / M |
| --- | --- | --- | --- | --- |
| 0 | biped (`bipd`) | `bipeds` +360 / 372 | +372 | 0x84B067F0 / 0x140F11710 |
| 1 | vehicle (`vehi`) | `vehicles` +384 / 388 | +396 | 0x84B62F40 / 0x140F231A0 |
| 2 | weapon (`weap`) | `weapons` +432 / 372 | +444 | 0x82AC8E78 / 0x140EA8310 |
| 3 | equipment (`eqip`) | `equipment` +408 / 344 | +420 | 0x84B453E8 / 0x140F1F520 |
| 4 | terminal (`term`) | `terminals` +492 / 196 | +504 | `device_place` only |
| 5 | projectile | none | | |
| 6 | scenery (`scen`) | `scenery` +336 / 384 | +348 | 0x84C257A0 / 0x140F714C0 |
| 7 | machine (`mach`) | `machines` +468 / 392 | +480 | 0x84B661E0 / 0x140F24870 |
| 8 | control (`ctrl`) | `controls` +516 / 384 | +528 | 0x84BA2FB0 / 0x140F2FA90 |
| 9 | dispenser (`dspn`) | `dispensers` +540 / 376 | +552 | — / 0x140FB9000 |
| 10 | sound_scenery (`ssce`) | `sound scenery` +564 / 212 | +576 | 0x8357A8F8 / 0x1405B69C0 |
| 11 | crate (`bloc`) | `crates` +1592 / 380 | +1604 | 0x84BDEE18 / 0x140F83BF0 |
| 12 | creature (`crea`) | `creatures` +1668 / 160 | +1680 | none |
| 13 | giant (`gint`) | `giants` +588 / 208 | +600 | 0x84C05188 / 0x140FB1760 |
| 14 | effect scenery (`efsc`) | `effect scenery` +612 / 344 | +624 | 0x862D8070 / 0x1416B7850 |
| 15 | spawner (`spnr`) | `spawners` +636 / 192 | +648 | none |

Every type also runs `object_place` X 0x84A4FDC0 / M 0x140E4B0C0 (nav-mesh, command links: nothing visual);
devices run `device_place` (§13).

### 1.2 Which placements exist (gates, in the order tested)

`f` = `placement flags` (+4): bit 0 `not automatically`, 4/5/7 `lock type / transform / name to env. object`,
6 `never placed`, 8 `create at rest`, 9 `store orientations`, 10 `pvs bound`, 11 `startup`, 12 `attach
physically`, 13 `attach with scale`, 14 `no parent lighting`. There are **no difficulty bits**.

| Gate | Rule | Evidence |
| --- | --- | --- |
| Global pass | create iff `!f.0 && f.11 && !f.10` | `scenario_object_is_placed_globally` X 0x84A63858 / M 0x140E2C980 `[read]` |
| Zone-set pass | create iff no live object has this placement's object id, `!f.10`, not global, `!f.0`, and `can attach to bsp flags (+140) & active BSP mask ≠ 0` | X 0x84A61950, 0x84A630A8; M 0x140E29490–0x140E29537 `[read]` |
| PVS-bound (`f.10`) | not created by either pass. At zone-set activation each is created, its clusters recorded in a runtime block of the sbsp cluster, and deleted; `objects_activation` X 0x84A282D8 recreates it when one of those clusters becomes active. `f.0` is not tested | `[read X]`; M 0x140E2ACF0 tests `f & 0x400` `[read M]`. `[tag]` m60: ≥ 11 of 26 bipeds (posed corpses) |
| MP only | types in mask 0xBCF (biped, vehicle, weapon, equipment, scenery, machine, control, dispenser, crate) are skipped when their (remapped) definition has a map-variant quota: §1.7 | `c_map_variant::can_place_scenario_object` X 0x8302F9F0 / M 0x1402E9F10 `[read]` |
| Per object | skip if `type` (+0) is NONE, or `name` (+2) is set and an object with that name is alive | `object_new_from_scenario_internal` X 0x84A4F8C0 / M 0x140E4A880 `[read]` |
| | skip if `f.6` or the palette tag is NONE | `object_placement_data_new_from_scenario_object` X 0x84A5F0E8 / M 0x140E29E70 `[read]` |
| | game-engine rules (§1.7); with zeroed `multiplayer data` only the definition-type rules remain | `object_placement_allowed_by_game_engine` X 0x84A5FA08 / M 0x140E289F0 `[read]` |
| | definition tag must be available in the active zone | `object_definition_can_be_placed` X 0x84A64388 `[read X]` |

`not automatically` placements exist only after a script `object_create` (`object_new_by_name` X 0x84A3B510);
`[tag]` m90: 286 of 420 crates, 42 of 61 machines.

**`can attach to bsp flags` is 0 in loose tags** (`[tag]` every placement of GV, m60, m90) and is computed at
zone activation: `scenario_placement_update_bsp_attachment` X 0x84A623B0 → `scenario_object_update_can_place_
flags_no_parent` M 0x140E2CA30 `[read]`:

- runtime policy (`get_runtime_object_placement_policy` X 0x84A639A8 / M 0x140E28790) from `bsp policy` (+54):
  `always placed` → 0; `manual bsp placement` → 2; `default` → 0 for biped, vehicle, weapon, equipment, crate,
  creature, giant (mask 0x380F) and 1 for the rest;
- policy 2: flags = `manual bsp flags.flags` (+92); policy 1: `1 << origin bsp index` (+112; −1 gives no real
  BSP) | geometric; policy 0: geometric only. "Geometric" = the BSPs of the active mask that contain the object's starting bounding sphere
  (`calculate_object_creation_bsp_attachment` X 0x84A63F60 / M 0x140E28150; body not read);
- placement with `parent object`: the ultimate parent's flags | own manual flags; a sky parent gives that sky's
  `active on bsps` (X 0x84A621B8 `[read X]`).

`manual bsp flags.flags` is itself rebuilt after the layer merge from `references block` (+80, sbsp tag refs):
bit j set when a reference equals `structure bsps[j].structure bsp` (`ManualBspReferenceFlags::BuildFlagsFrom
References` X 0x833B4F70 `[read X]`). `[tag]` m90: 45 of 64 scenery, 58 of 420 crates are manual.

On a zone-set switch an object survives if policy 0, or `+140 & new mask` (X 0x84A60D28 `[read X]`).

### 1.3 The placement datum → `s_object_placement_data`

MCC struct: definition +0, object id +4, variant +12, placement index +16, policy +20, flags +24, position +28,
forward +40, up +52, scale +88, colours +128 / +132, parent +456 / +460 / +464, multiplayer properties +472.

| Field | Use at create |
| --- | --- |
| `type` (+0) → palette → tag | MP: bipeds / vehicles / weapons / equipment remapped through the game variant's vehicle / weapon / equipment set (`object_placement_remap_object_definition_for_game_engine` X 0x84A5F868 / M 0x140E2B660) |
| `position` (+8) | copied (parent's world position if a live parent exists) |
| `rotation` (+20: yaw, pitch, roll, radians) | `vectors3d_from_euler_angles3d` M 0x1400B5470 → `matrix4x3_rotation_from_angles` M 0x1401EB790 `[read M]`. With c/s of yaw (y), pitch (p), roll (r): **forward = (cy·cp, sy·cr − cy·sp·sr, sy·sr + cy·sp·cr); left = (−sy·cp, cy·cr + sy·sp·sr, cy·sr − sy·sp·cr); up = (−sp, −cp·sr, cp·cr)**. Only forward and up are stored. I.e. yaw about Z, then pitch about world Y (positive raises forward), then roll about world X `[inferred from the matrix]` |
| `scale` (+32) | ≤ 0 → 1.0. `[tag]` most placements store 0 |
| `object id` (+108: unique id, origin BSP, type, source) | copied to the object; `source` 0 structure, 1 editor |
| `parent id` (+130 name index, +132 parent marker, +136 connection marker), `f.12/13/14` | §1.4 |
| `gravity override` (+48), nav-mesh flags | copied (physics / navigation only) |
| `Light Channels`, `light airprobe name`, `editor folder`, `script flags` | not read by the placement-data builder (`light airprobe name` is resolved later, inside `object_new`: §2.3 row 1; light channels gate visibility: §12) |
| `permutation data` (+160 `variant name`, +164 `active change colors`, +168… four `rgb_color`) | read **only** for biped, vehicle, weapon, terminal, scenery, machine, control, dispenser, crate, giant (mask 0x2BD7): variant → model variant; colours converted to real RGB with the active bits `[read]`; that they override the tag's change colours is `[inferred]` |
| `create at rest` (`f.8`) | forced on by both load passes for every type except control, sound scenery, effect scenery, spawner |

Per-type extras:

| Type | Field | Use |
| --- | --- | --- |
| biped, vehicle, giant | `body vitality` (+184), `flags` (+188) | vitality > 0 is applied; bit 0 `dead`: body depleted silently, weapons and equipment deleted, `unit_died` — **drawn as a corpse**; bit 2 `not enterable by player` (`unit_place` X 0x84A8ED40 `[read X]`; M 0x140E83D90 not re-read). Vehicle bit 1 `opened`: two open-state values = 1.0 |
| weapon | `rounds left / loaded` (+184/+186), `flags` (+188) | ammo; bit 0 at rest, else z + 0.05 `[read]` |
| scenery | `Lightmapping policy` (+186) | starts the graph's `idle` animation (id 69) `[read]`. The policy is **not read at runtime**: `scenery_lightmapping_policy` X 0x84C25750 reads the scenery *tag's* policy `[read X]` |
| scenery, crate, vehicle, giant, machine | pathfinding policy | collision-culling flags only |
| machine, control | `flags` (+192) | behaviour (automatic operation, one-sided, usable sides) only |
| effect scenery | `effect size scale` (+160) | > 0.0001 → the effect's scale |

Child objects: `object_new` calls `object_create_children` X 0x84A4A308 `[read X]`: every entry of the model
variant's `objects` block is created and attached to its marker.

### 1.4 Parenting

- `parent object` (+130) is an **object name index**. At creation, if a *live* object has that name (and is not
  this object): placement data gets the parent index, `parent marker`, `connection marker`, and the parent's
  world position; `f.12` → physical attach `[read]` (M 0x140E29E70 tail).
- `object_new` then calls `object_attach_to_marker(parent, parent marker, child, connection marker)`
  X 0x84A34800 → `…_immediate` X 0x84A34998 `[read X]`: the child is **snapped to the parent's marker** (its
  `connection marker`, or its origin when none, aligned to the marker), then made a child of the marker's node.
  The placement's own position and rotation are not kept as an offset.
- Order: a child placed before its parent (lower type number or index) is created unattached; after each pass
  `scenario_objects_synchronize_parent_placement` X 0x84A65218 / M 0x140E2CB10 re-places every object created
  in that pass whose parent now exists. `[tag]` parents are rare: m90 has 4 parented placements, m60 and GV none.

### 1.5 Objects from structure (`smet`) and prefabs

- `structure bsps[i].structure metadata` (+32) → `smet`: `Object Palette` (+36; `definition`) and `Objects`
  (+48, 84 bytes: `rotation` quaternion +32, `translation` +48, `scale` +60, `palette_index` +64, `flags` +66,
  `unique id` +68, `exported object type` +72, `scenario object name` +76, `variant name` +80).
- At scenario postprocess, per BSP: delete placements with `source == structure` whose origin BSP is this one,
  merge palettes, then **append one placement per `Objects` element** to the block of its type: `f` bits 4, 5, 7,
  object id (structure, bsp i, unique id), position, scale, rotation (quaternion → matrix → Euler), variant
  name, and a new `object names` element (`StructureMetaDataMerger::AddNewObjects` X 0x82D87828 / M 0x140161A60,
  `CopyScenarioObjectFromStructureObject` X 0x82D87F18 / M 0x140162F40 `[read]`; M 0x140161A60 will not
  decompile). They are then ordinary default-policy placements. All other fields are block defaults.
- `[tag]` loose scenarios hold **no** `source == structure` placement (GV, m60, m90); 43 of 280 `smet` tags have
  `Objects` (≤ 31; e.g. m90 `00_trench_a`: door machine `maya_tr_a_b1_a_left`). **A previewer must read them.**
- Prefabs: `PrefabBuilder::AddEnvironmentObjectsToBSP` X 0x82DE7610 / M 0x140151730 `[read]` appends the prefab
  BSP's objects — its `(DEPRECATED) environment objects` (sbsp +528, palette +516) or else its own `smet` — to
  the level's (position through the reference matrix, scale × reference scale, rotation = q(M)·q), so they
  become placements by the step above. `[tag]` 0 of 2,624 prefab BSPs have such objects and no `smet` lies in a
  prefab folder: **in the kit, prefabs bring no objects.**

### 1.6 Layers and names

- `LoadHierarchyRecursive` X 0x82CF0AF0 loads every `child scenarios[]` entry: **no game-mode or layer
  filter**; `scenario_make_flags_and_prune` X 0x82C4B550 deletes blocks only under the developer globals
  `prune_scenario_*` `[read X]`.
- `PreprocessForMerge` / `PostprocessAfterMerge` X 0x82CF17D0 / 0x82CF1858 call each postprocess aspect's
  hook; the one found is the manual BSP flags rebuild (§1.2) `[read X]`. `editor folders` are not read at create.
- `object names` (+324, 8 bytes): children carry their own (`[tag]` GV `_ordnance`: 247 names, 26 scenery).
  The placement's `name` / `parent object` indices are block indices, remapped by the merge (round 1 §10.5). At
  postprocess `scenario_placement_postprocess_object_names` X 0x84A62728 fills a name's `object_type` /
  `scenario_datum_index` from the first placement that uses it (only when both are NONE; else it logs
  `object_names:collision`) `[read X]`. A previewer should build name → placement from the placements.

### 1.7 Multiplayer and Forge

1. `game_engine_initialize_for_new_map` X 0x8303CE68 / M 0x14024ABE0: if the game options' map variant
   `is_built_from_scenario` (the default variant) → `c_map_variant::rebuild_from_scenario` X 0x8302A860 /
   M 0x1402F3280 `[read]`; otherwise `rebuild_from(saved variant)` X 0x830280F0 `[read X]`.
2. `rebuild_from_scenario`: for the types of mask 0xBCF, each placement whose definition has a `multiplayer
   object` block (obje +340) **and** appears in `scenario.map variant palettes` (+708; `find_quota_index`
   X 0x8302A9A8 / M 0x1402EFA90) becomes a variant object (651 slots × 76 bytes: position, forward, up, scale,
   palette entry, multiplayer properties) — `RegisterScenarioObject` X 0x8302D340 / M 0x1402E77E0. Multiplayer
   object types 30, 32–35 (ordnance drop points) go to `RegisterLegacyOrdnanceDropPoint` X 0x8302C8A0 /
   M 0x1402E6EB0 (object taken from the scenario's `Drop sets` / `scenario_ordnance_list`, not the placement).
3. Those placements are skipped by §1.2; at round start `create_all_objects` X 0x830306D0 / M 0x1402EA370 →
   `create_object` X 0x83030588 / M 0x1402EA740 builds placement data from the slot and calls `object_new`.
   Every other placement (sound scenery, effect scenery, terminals, non-palette definitions) takes §1.2.
4. Game-engine rules, from `multiplayer data` (struct offsets: `game engine symmetric placement` +128, `game
   engine flags` +129, `owner team` +130, `spawn flags` +131, `spawn time` +160):
   - symmetry ≠ `ignore` (not in Forge): symmetric rules need 1, asymmetric need 2;
   - engine flags ≠ 0: the running engine's bit must be set;
   - `hide unless megalo required` (bit 2): exists only if `engine->requires_unplaced_object` — campaign: never;
     custom (megalo): one of the variant's object filters (type + label + user data + team) or megalo label
     filters matches the placement's `megalo label`s; Forge: the same, or "requires all objects"
     (X 0x836D8D10, 0x83431400, 0x8388DF10 `[read X]`);
   - `is shortcut object` (bit 3), and definition types grenade / equipment / powerup / turret, are dropped when
     the variant disallows them.
5. `object_new`: a definition whose `multiplayer object[0].flags` bit 0 `only visible in editor` is created
   **hidden with physics off**, unless in Forge (X 0x84A2C430; M 0x140E49AC4–0x140E49AE8 `[read]`).
6. `[tag]` GV (10 files): 478 scenery, 71 machines, 69 crates, 20 vehicles, 13 dispensers, 6 effect scenery,
   252 sound scenery; `hide unless megalo required` on 247 scenery, all machines and dispensers, 59 crates,
   7 vehicles (labels `dominion`, `team_spawn`, `ctf`, …); 12 palettes. Forge canvas `ca_forge_erosion`: 23
   scenery, 370 sound scenery, 17 palettes, nothing else.
7. Shipped Forge maps are map-variant files handed in through the game options (`extract_map_variant_from_
   blf_buffer` X 0x833F93D8, not read): the kit has no map-variant tag group and no such file `[tag]` (`find`
   over `tags`, `maps`, `user`, `bin`).

**Previewer.** (a) Shipped MP map: root + children; draw placements passing §1.2, skipping `hide unless megalo
required` ones by default (or filter by label per mode), skipping definitions flagged `only visible in editor`,
treating `symmetric` / `asymmetric` as a mode choice. Vehicles and weapons without the flag stand at t = 0.
(b) Forge canvas: the same gives the bare canvas; pieces come only from the palettes + a variant file.

## 2. Object lighting in a level

### 2.1 The path, end to end

| Step | Function (X / M) | What it does |
| --- | --- | --- |
| Per visible object, per frame | `update_cached_render_values` X 0x82A93920 → `object_update_cached_render_lighting(object, distance)` X 0x82A81160 / M 0x1408A87D0 `[read]` | Finds the object's *lighting parent* and its cached `object_render_state` (data array at TLS +6384 in MCC), refreshes it, returns a pointer to the state's **current** `render_lighting` (state +336). |
| Refresh | `object_refresh_lighting(state, object, distance)` X 0x83ABFF68 / M 0x1408A7D10 `[read]` | Decides whether to resample; resamples into the **desired** half of the state; moves or interpolates desired → current; fixes up the shadow direction (§3.2). |
| Sample | `lights_prepare_for_object_static_new(object, force, sample*, had_sample, &frame)` X 0x84C2D4A8 / M 0x140FA4090 `[read]` | The source-selection rule of §2.3. |
| Draw | `s_render_type_default_opaque::render_object_mesh_parts` X 0x82A9EC88 / M 0x1408F5DF0 → `c_object_renderer::setup_per_object_render_state` X 0x83B20EE8 / M 0x1408F7600 → `c_lighting_interface::setup_object_lighting_for_pass(render_lighting, object Lbsp, object, pass, first_person)` X 0x83B03810 / M 0x1408C3F30 `[read X; M: call order and constant ids read in disassembly — Hex-Rays refuses the MCC function]` | Turns the current sample into shader constants (§2.6), once per object per pass (2, 7, 20 only). |
| Per part | `c_object_renderer::render_object_mesh_part` X 0x82A9E6A0 / M 0x1408F5BB0 `[read]` | Chooses the lighting policy flags handed to `select_mesh_entry_point_for_pass` (§2.7). |

`render_lighting` = { shadow direction (vector3, +0) · `s_geometry_sample`
(268 bytes, +12) }. The state holds two: desired at state +28, current at
state +336 (MCC; the 360 offsets are 8 lower for the second).

### 2.2 When an object is resampled, and interpolation

`object_refresh_lighting` `[read]` (M 0x1408A7D10; identical logic on 360,
flag bits renumbered). `n` = frames since the last sample, `r` = the object's
bounding radius, `d` = distance moved since the last sample.

| Case | Result |
| --- | --- |
| Object is a **sky** (type 6 and scenery datum flag 4 at +1136) | Never sampled: state flags get "has current" + "settled" and the function returns. The sky keeps the cleared sample (all colours 0; §2.5). |
| First use of the state (no current sample), or the debug refresh flag | Sample now; desired is **copied** to current (no fade-in). |
| Time already spent on object lighting this frame > throttle value (`c_performance_throttles` +28, a float) | No sampling this frame. |
| Otherwise | Resample when `d > max(0.05, r · max(0.05, 0.2 / n))` **and** `n > 5` frames. If the object was rendered last frame and already has a sample, that is further limited to `n > 60`, or `n > max(2, 2 · distance)` when the camera distance passed in is < 30 wu. An object that is not moving (speed < 0.001 wu/s, not flagged 19/35 in `object data flags`) and whose sun state has not changed is marked settled and left alone. |
| After such a move, unless `model.flags` bit 4 `locked precomputed probes` | State flag 8 is set, which **retires the placement's named air probe** (§2.3 row 1): an object that has left its placed spot is lit like any other. |
| Desired → current | When interpolation is on (MCC global = 1) and the state already had a current sample: `interpolate_lightmap_sample(current, desired, t)` (X 0x83AC0F90 / M 0x1408A6C20) with `t = min(1, speed_factor · game speed)`, `s = clamp((speed − 0.15)/29.85, 0, 1)`, `k = clamp(s / r, 0.1, 1)`, `speed_factor = max(0.1·k, 0.1/k)` — i.e. **at least 10 % of the remaining difference per frame**; the shadow direction moves at `0.1 · t`. Otherwise current = desired. |

So a still object is sampled **once**, at first visibility, and a static
preview needs exactly one evaluation per object with no temporal blend.

**Children and held objects** `[read]` M 0x1408A87D0: the lighting parent is
found by walking `parent` (object +36) upward until an object with data flag
bit 40 or no parent. A child **copies** the parent's desired and current
lighting. The one exception: when the parent's state has flag 0x10 (its
sample came from a carrier's object-space probe, §2.3 notes) and the child's
`object.flags` bit 2 `first class child` is clear, the child samples for
itself. Weapons in hand,
attached crates, turrets on vehicles therefore share the carrier's lighting.
First-person arms and weapon go through the same call from
`render_visibility_add_first_person_object_to_items` (X 0x82AC2898, a caller
of `update_cached_render_values`; body not read) and so are lit by the
player biped's sample `[inferred]`; the authored probe applies to them only when
its `Apply to First Person Geometry` byte is set (§2.6). An object with data
flag bit 22 has the cinematic lighting applied on top
(`s_cinematic_sh_lighting_interface::apply_cinematic_lighting`, not read).

### 2.3 Where the sample comes from

`lights_prepare_for_object_static_new` `[read]` X 0x84C2D4A8 / M 0x140FA4090.
`O` = `object` definition, `P` = object position (+64), `r` = bounding radius
(+76). Outcome codes of the helpers: 0 = got a sample.

| # | Condition | Source |
| --- | --- | --- |
| 0 | The object has multiplayer properties with flag bit 0 (multiplayer datum +20) | **No sample at all** (returns false; the state stays cleared = black, §2.5). Which objects carry that bit was not traced (§15). |
| 1 | The object's air-probe id (object +540) is set, `scenario.new lightmaps` is set, and the state is not flagged 8. The id is resolved in `object_new` by M 0x140E5B4A0 `[read M]` from the placement's `light airprobe name` (object datum +100): the reserved string id 506 → "nearest" (0xFFFA); otherwise the **nearest `Lbsp.airprobes` element with that name** over all BSPs → (BSP << 24) \| index; otherwise the `scenario.airprobes` element with that name → (254 << 24) \| index; otherwise none | Low 24 bits = 0xFFFA → `lights_airprobe_lighting_at_point_new(P)` (rule §2.4 with no distance limit). Otherwise `c_geometry_sampler::sample_one_air_probe(P, id)` (X 0x8338A9D8 / M 0x1404F69F0): id high byte = BSP index, low bits = index into that BSP's `Lbsp.airprobes`; high byte 254 = index into `scenario.airprobes` (+2056, 20 bytes: `airprobe position`, `airprobe name`, `BSP index`), resolved **by name** to the `Lbsp.airprobes` element of an active BSP with the same `airprobe name`. Success ends the rule. |
| 2 | *Probe-first objects*: `O.model` set **and** ( `model.flags` (+400) bit 3 `model use airprobe lighting first` **or** `O.flags` (+28) bit 3 `object samples lightprobes only` **or** the object is a machine (type 7) ) | `lights_airprobe_lighting_at_point_new(P)`; if the render model has `forge lightmap atlases` (+384) set, the visibility-tested variant of §2.4 is used. Success ends the rule. |
| 3 | Everything else, and 1–2 on failure | **Ray cast to a lightmapped surface**: `lights_distant_lighting_at_point_new` (X 0x84C2DFE8 / M 0x140FA34A0 `[read X; MCC body does not decompile, callees match]`) → `c_geometry_sampler::sample` (§2.5). Rays, all starting at `P` (scaled by `R = max(r, 0.4)`): default = one ray **world-down, 10·R** (start lifted by `r`, or `0.1·r` for a vehicle with r > 2); bipeds and scenery = three rays: 3·R and 4·R along the object's own negated axis (the second vector of its orientation pair — its up `[inferred]`; so wall- and ceiling-mounted scenery samples the surface it sits on), then 10·R world-down (a biped with damage flag 2 tries world-down first); airborne things (flying vehicle types mask 0x2924, flying bipeds, creatures with physics flag 4) = 2·R down then 2·R up; `O.flags` bit 15 `object is always on the ceiling` = one ray up 3·R; `O.flags` bit 5 `search cardinal direction lightmaps on failure` or object data flag 11 = nine fixed directions of length `max(r, 0.05)`. The first ray that hits a lightmapped surface wins. |
| 4 | Step 3 failed (codes 1, 2) | `lights_airprobe_lighting_at_point_new(P)` (§2.4, any distance). |
| 5 | Step 3 succeeded and the sample is not already a pure air-probe sample | `sample_air_probes(P)` is evaluated as well. If the surface hit is nearer than `max(2, 2r)` **or** nearer than the nearest air probe: keep the surface's vMF lobes and take **only the SH** (sample +120…+227) from the air probes. Otherwise the **whole** sample is replaced by the air-probe one. |
| 6 | A pure air-probe sample whose analytic light is the sun (index 0xFFFF), on a vehicle, or on a biped / giant whose unit field +1180 is set (`DoesUseAccurateSunBehavior`, M 0x1404EFB30; the field was not decoded) | the sample's sun half (+116) is forced to 1. |
| 7 | A surface sample (not pure air probe); switch `ObjectLightingUpperHemisphereRemoveEnable` (MCC byte = 1) | `RemoveHemisphereFromSHTerms(SH, surface normal)` (X name; M `sub_140417150`, does not decompile, body not read): the hemisphere of the air-probe SH that faces the sampled surface's normal is removed, since the surface's lobes already carry that light `[inferred from the name]`. |

Notes:

- `O.flags` bit 16 `sample enviroment lighting only ignore object lighting`
  and data flag 11 are passed down to the ray cast so that it ignores other
  objects `[read X]`.
- An object standing on a moving physics object whose render model has its
  own `Lbsp` (a lightmapped vehicle/lift) takes that carrier's current sample
  and the nearest of the carrier `Lbsp`'s **object-space air probes**
  (`c_geometry_sampler::SampleSingleObjectProbe` X 0x8338D060) `[read X]`.
- `[tag]` Kit-wide: 77 of 2,435 `model` tags set `model use airprobe lighting
  first`, 0 set `locked precomputed probes`; `object samples lightprobes only`
  is set on 363 of 1,465 crates, 24 of 503 scenery, 13 of 360 machines, 6 of
  79 vehicles; `search cardinal…` on 3 bipeds; `always on the ceiling` on 1
  machine. So for most scenery and crates the engine's answer is the ray cast
  of step 3 blended with air probes by step 5.

### 2.4 Air probes

`c_geometry_sampler::sample_air_probes(P, sample, max_radius, &closest, visibility_tested, object)`
X 0x8338AD20 / M 0x1404F5820 `[read]`.

Data: `Lbsp.airprobes` (+1000, 80 bytes): `airprobe position` (+0), `airprobe
name` (+12, string id), `BSP index` (+16), `analytical light index` (+20),
`sh terms` (+24: red, green, blue × 9 half floats — order-3 SH), `analytical
visibility` (+78, half). Only the BSPs in the current zone set's `runtime bsp
zone flags` (+276) that have an `Lbsp` are searched; nothing is done when
`scenario.new lightmaps` is unset or the MCC enable byte (= 1) is off.

1. **Closest probe** over all those BSPs by straight distance. (Visibility
   variant, used for Forge-atlas models: BSP 0's probes are sorted by
   distance and the first with a clear line to `P`
   (`environment_only_test_points`) wins; if none or it is in another BSP than
   the object, the nearest is used.)
2. Let `N` = that probe's **name** and `B` its BSP. Collect up to **6**
   probes of BSP `B` with name `N` within `max_radius` of `P`, keeping the 6
   nearest. (`max_radius` = FLT_MAX on the plain calls; `max(2, 2r)`-limited
   only through step 5 of §2.3.)
3. Weights `w_i = 1 / max(0.01, d_i)³`, normalised.
4. SH = Σ w·SH_i (27 floats); analytic visibility = Σ w·clamp01(vis_i); the
   sample's BSP = the BSP of the heaviest probe; `closest` = distance to the
   closest probe.
5. The vMF lobes are **derived from the SH**: the SH is evaluated along three
   candidate directions (`sub_140416E20`), luminance-ranked (0.212671,
   0.71516, 0.072169), and the two brightest become lobe 0 and lobe 1
   (direction, colour) (M `sub_140416BB0`); lobe-0 `w` of the colour vector =
   the analytic visibility. The sample is flagged *pure air probe* (+267 = 1)
   and its peak luminance stored (+260).
6. The analytic light comes from the closest probe's `analytical light index`
   through `s_geometry_sample::SetAnalyticLightInfo` (X 0x82B36300 / M
   0x1404F1B40): 0xFFFF and `Lbsp.flags` bit 9 `Floating shadows enabled` →
   direction = −`Lbsp +36`, intensity = `Lbsp +48`, "is sun"; another valid
   index → `stli.generic light instances[index]` (96 bytes): position/direction
   from instance +44, colour × intensity from its definition (456 bytes;
   degamma'd when instance +40 == 2).

Because probes are grouped **by name**, a named probe set is a designer-drawn
lighting zone: an object is lit by the ≤ 6 nearest members of the set its
nearest probe belongs to. `[tag]` `levels\multi\ca_gore_valley\ca_gore_valley.scenario_lightmap_bsp_data`:
220 `airprobes` in 30 names (`lightprobevolume2` × 64, `lightprobevolume11`
× 20, …) — the names are light-probe *volumes*; `analytical light index`
is −1 on 131 and 0xFFFF (sun) on 89; `analytical visibility` is 0 on 131,
1.0 (0x3C00) on 87, fractional on 2. The vista BSP's `Lbsp` has 0 air probes.
No placement in Gore Valley (909 checked) or `m60_rescue` (1,031) sets
`light airprobe name`, and `scenario.airprobes` is empty in all Gore Valley
scenarios: the baked probes are authored elsewhere (`structure_meta.Airprobes`,
merged by `Scenario::MergeAirprobeMetadata` X 0x82E69FA8, not read).

### 2.5 The sample (`s_geometry_sample`, 268 bytes, MCC)

| Offset | Content |
| --- | --- |
| +0 | sample position |
| +12 | lightmap UV of the hit (surface samples) |
| +20 | **dual vMF**, 4 × float4, the exact layout of `ps_model_vmf_lighting`: lobe-0 direction.xyz, w · lobe-0 colour.rgb, **w = analytic (sun) visibility** · lobe-1 direction, w · lobe-1 colour, w |
| +84 / +96 / +108 | analytic light direction-or-position · colour×intensity · byte "is the sun" |
| +112 | analytic light index (−1 none, 0xFFFF sun) |
| +116 | half: sun visibility at the object (0xBC00 = −1 = "ask the sun-occlusion query", `c_sun_visibility::BatchOcclusionQuery` M 0x1408BB070) |
| +118 | short: BSP index the sample belongs to |
| +120 | SH: red 9 floats, green 9 (+156), blue 9 (+192) |
| +228 | albedo sampled at the hit (optional) · +240 surface normal / up |
| +252 | byte valid · +256 float, +260 float (peak luminances; `confidence = min(0.99, f256/f260)`, or 1 for a pure air-probe sample: `CalculateConfidence` M 0x1404EFA40) |
| +264 | half blend factor · +266 byte second BSP index (0xFF none) · +267 byte **pure air probe** |

Cleared state (`s_lightmap_sample::clear` M 0x1408E6FE0, used when a state is
allocated): lobes `(0,0,1,0) (0,0,0,0) (0,0,1,0) (0,0,0,1)`, SH 0, analytic
index −1, BSP −1. **An object that never gets a sample is black** (apart from
self-illumination and dynamic lights).

**Surface samples** (`c_geometry_sampler::sample` X 0x8338D1C0 / M 0x1404F4660
`[read X; MCC does not decompile, its call sequence matches]`): the ray is
tested against structure and instanced-geometry triangles; from the hit come
the BSP, the cluster or instance, the lightmap UV and the normal. Then by the
kind of lightmap record on that surface: per-pixel → the lightmap textures
are **point-sampled on the CPU** at that UV (`sample_lightprobe_textures` X
0x8338E410) giving a dual vMF; per-vertex → interpolated from the per-vertex
data; single-probe instance → that `Lbsp.probes` element (`vmf terms`, 16
halves). The analytic light index comes from the instance record. If the BSP
hit has no valid lightmap, is of lightmap type 1, or its `Lbsp.flags` has bit
7 `faked lightmap tag for cache build`: the default lobes of round 1 §3.4
with up normal and white albedo. A surface sample carries **no SH of its
own**; the SH is filled from air probes by §2.3 step 5.

### 2.6 From the sample to shader constants

`setup_object_lighting_for_pass` `[read X 0x83B03810; M 0x1408C3F30 by
disassembly: same call order, ids below]`. Returns without touching anything
(leaving the frame's `setup_default_lighting` constants) when lighting is
forced to default **or no active BSP has a lightmap**
(`c_structure_renderer::lightmaps_available_on_any_active_bsp` M 0x14088C220).
`S` = the current sample, `bsp` = S +118, `c` = confidence.

| What the previewer fills today | MCC id (name) | Real source |
| --- | --- | --- |
| vMF lobes | 0x220008 ×4 `ps_model_vmf_lighting` | `S +20` (4 vectors) with lobe-0 colour × `direct` and lobe-1 colour × `indirect`; both scales = the authored-probe factor `A` below (debug toggles = 1). `[1].w` stays the analytic visibility — `[source]` `VMFSetAnalyticLightScalarFromAirprobe` reads it. |
| SH probe | 0x220000 ×8 `ps_model_sh_lighting` | `S +120` packed by `SetLightmapSHConstants` (M 0x1408C38F0): `[7].xyz = −S.normal` (+240), `[7].w = 1 if c ≠ 1 else 0`. Before packing the SH is scaled: **ordinary objects: SH × c**. Bipeds (or children of a biped), vehicles, and anything under a cinematic authored probe: SH × c, then blended with the level's authored probe (below). `[source]` `[7].w` gates the *linear vMF* term in `LinearSHClampedCosineConvolution`: **for a pure air-probe sample (c = 1) the lobes contribute nothing and all diffuse light is the quadratic SH**; for a surface sample the lobes light the object and the SH is added scaled by c ≤ 0.99. |
| Authored probe | (folded into the two above) | `structure bsps[bsp].authored light probe` (+104; vehicles use `vehicle authored light probe` +120 when set) → `aulp`: `GetBlendedProbe` (M 0x1408C28F0): `SH = Authored Intensity Scale (+12) × raw sh data (+20, 27 floats; rotated into camera space when Is Camera-space +128) + SH × Generated Air Probe Intensity Scale (+16)`; `A` = that second scale (1 without a probe). Only for bipeds and vehicles; for first-person geometry only when `Apply to First Person Geometry` (+129). When the sample straddles two BSPs (S +264 ≠ 1 and S +266 valid) the result is lerped with the other BSP's blend. `[tag]` 100 `aulp` tags in the kit; 158 BSP entries reference one (round 1). |
| Sun term | `EngineModelLightingPS` v12–14 (round 1 §3.4) `ps_floating_shadow_light_direction / _intensity / ps_static_floating_shadow_sharpening`, bool `ps_boolean_using_floating_sun` | `c_lightmap_shadows_view::SetShaderConstantsForFloatingShadow(bsp, A, pass, unit_flag)` (X 0x83A97178 / M 0x140893420): direction and intensity of **the sample's BSP** (`Lbsp +36 / +48`, intensity × `A`), the bool = that BSP has a sun; the cascade extents (`.w`) are 0 unless floating shadows were rendered this frame (and always 0 for units with unit flag 27). With extents 0 the sun reaching the object is `[1].w` × shadow-mask terms, exactly as for structure (round 1 §3.5). |
| Baked sun scalar | `ps_model_vmf_lighting[1].w` | analytic visibility of the sample: weighted probe `analytical visibility`, or the lightmap's analytic channel at the surface hit. |
| Sun scale | 0x1F0002 `ps_bsp_lightmap_scale_constants` | `(per-BSP analytic scale × global analytic scale (=1), **0.3**)`. The `.y` minimum-direct-under-shadow is the constant 0.3 for objects in both builds; the `aulp +132` value is used on the structure path only. |
| Analytic light | 0x22000F ×5 (`ps_analytic_light_position`, `_intensity`, gobo rotation ×3), bool 0x40200000 `ps_boolean_using_analytic_light` | Only when `S +112` is a real index and the sample is not sun-lit: `GetAnalyticLightData(index, bsp)` (M 0x1408C2550), intensity × `A`. Otherwise the five vectors are zero and the bool false. |
| Gobo | texture slot 15 (11 on 360), bool 0x80200000 `ps_boolean_using_analytic_light_gobo` | the analytic light's gobo bitmap if it has one. |
| Lightmap flags | bool 0xC0200000 `ps_boolean_using_static_lightmap_only` | `object.flags` bit 4 `object uses only own static lightmap`; when set the floating-sun and analytic bools are forced false first. `[source]` it switches off the SH for `LM_OBJECT`. |
| Object lightmap extras | 0x1F0000 ×2 / 0x180000 (compression constants), 0x210009 ×3 `ps_light_rotation` | Only when the render model has an `Lbsp`: its compression scalars (round 1 §3.4 formula, scales 1) and, if it has a per-pixel colour bitmap, the object's world matrix. |

### 2.7 Which entry point an object's mesh draws with

`render_object_mesh_part` `[read]` X 0x82A9E6A0 / M 0x1408F5BB0, feeding
`select_mesh_entry_point_for_pass(mesh, pass, lightmap_available, flags)`
(round 1 §2.4).

| Case (first match) | `available`, flags | Entry in pass 2 |
| --- | --- | --- |
| Visible-object flag 0x200 (Forge-lit object) and pass 2 | `ForgeLightBaker::SetupForgeLitObject` result, 0x101 | **9 `static_per_pixel_forge`** when the baker has an atlas slot for the object (object +620 ≥ 0, baker enabled); else falls to the mesh-policy row. Binds the baker's runtime colour atlas to t26 and sun atlas to t25, sets `ps_forge_lightmap_packing_constant` / `_compress_constant` (M 0x14086BC70). |
| The render model has a **valid own lightmap**: `render_model.lightmap bsp data reference` (+368) set and `Lbsp.Checksum from Structure BSP` (+4) == `render_model.runtime import info checksum` (+8) (M 0x14039B8A0), and the part is not flagged `do not include in static lightmap` (part flags bit 11) | 1, 0x80 + record | `R = Lbsp.instances[mesh index]` (the index is the render model's **mesh index**): `R.pervertex block index` ≠ −1 → **11 `static_per_vertex_object`**; else `R.lightprobe texture array index` ≠ −1 → **10 `static_per_pixel_object`**; either field == 1 → the AO forms **37 / 36**; neither → 8 `static_probe`. |
| Otherwise | 0, 0 | by the mesh's `lighting policy`: 1 `single probe` / 2 `prt ambient` → **8 `static_probe`**; 0 `vertex color` → 17, which no kit material compiles. |

- Passes 7 and 20 map 8 → 23 / 33 and the per-pixel / per-vertex object
  entries → 21 / 22 and 31 / 32 as for structure.
- The scenario placement's `lightmapping policy` is **not read at draw time**;
  what decides is the model's own `Lbsp` record. Lightmapped objects still
  receive the level sample of §2.3 for their SH, sun and analytic light
  (`[source]` `LM_OBJECT`: visibility = the baked analytic scalar from the
  object's own lightmap, then the scalar is replaced by the air-probe one).
- `[tag]` 150 `render_model` tags set `lightmap bsp data reference`; 147 of
  the `Lbsp` exist and **all 147 pass the checksum test** (`runtime import
  info checksum` == `Checksum from Structure BSP`, e.g. `pedestals` 320082444),
  3 dangle. By round 1's bitmap census 37 of them have a per-pixel colour map
  and all 147 an analytic map and per-vertex data, so most are the `_ao`
  forms: baked occlusion on top of the level sample. 401
  `render_model_lightmap_atlas` tags exist: 319 under `…\forge\…` folders,
  82 elsewhere (the samples seen are `levels\dlc\dlc_forge_island\objects\…`).

### 2.8 Forge pieces

`ForgeLightBaker` (X 0x83A34C48…) is a **runtime GPU lightmapper**:
`WantToLightmap` (X 0x83A34D18, called from `main_game_start`) arms it when
BSP 0's `Lbsp` has `forge per-pixel color` (+1036) set — `[tag]` 10 level
`Lbsp` in the kit — and it then renders every Forge object's atlas chart
(`rmla`) into two runtime textures, with a spinner on screen. Its output is
not in any tag. A previewer cannot reproduce it cheaply; the faithful
fallback is the mesh-policy row (`static_probe` with the §2.3 sample), which
is also what the engine draws before the bake finishes `[inferred from the
`SetupForgeLitObject` early-outs]`. The baker's maths (`CalculateCombinedSHColor`,
`RenderDirectionalLight`, `RelightDecorators`) was not read.

### 2.9 With no lightmap data

| Situation | What the object gets |
| --- | --- |
| No active BSP has a valid lightmap | `setup_object_lighting_for_pass` does nothing; the object draws with the frame defaults of `setup_default_lighting(true)`: lobes `(0,0,1,0.1) (3,3,3,0) (0,0,−0.8,0.2) (1,0.9,0.9,1)`, SH cleared, `ps_debug_ambient_intensity` (0.2, 0.2, 0.3). This is the previewer's present stand-in and is correct for such levels. |
| Lightmaps exist, the ray hits a BSP without one | Default lobes in the sample, SH from air probes if any are in range. |
| Lightmaps exist, no ray hit and no air probe anywhere | The sample stays cleared: black. |
| `Lbsp.airprobes` empty | Step 5 of §2.3 never contributes: surface lobes only, SH 0. |

## 3. Shadows

### 3.1 Which objects cast a shadow

`RenderObjectGetShadowType` X 0x82B082B0 / M 0x1408A6370 (and the
definition-only form M 0x1408A64A0) `[read]`:

| Test, in order | Type |
| --- | --- |
| Object data flag bit 14, or `object.flags` bit 0 `does not cast shadow` | 0 none |
| In a cinematic, object data flag bit 19 | 1 or 2 by a cinematic setting |
| `object.lightmap shadow mode` (+60) = `never` | 0 |
| = `always` or `blur` | 2, except equipment, projectiles and sound scenery → 0 |
| = `default` | **biped, vehicle → 2 · weapon, crate → 4 · machine → 1 · everything else (scenery, controls, terminals, equipment, giants, creatures…) → 0** |

Type 2 = a real shadow map; 4 = the cheap blob; 1 = used by the cinematic and
visibility predicates (M 0x1408A8E80: "type 1 or 2"), its separate drawing
was not traced. `[tag]` `does not cast shadow` is set on 22 scenery, 12
crates, 6 machines, 3 each of bipeds, vehicles, weapons.

### 3.2 Object shadows in the frame

`c_lightmap_shadows_view::render` X 0x829C7E18 / M 0x140894F80 →
`render_third_person_shadows` X 0x83A98D18 / M 0x140896E40 `[read]`, plus
`render_first_person_shadow` (M 0x1408950C0, not read). Stage 9 of round 1.

| Topic | Rule |
| --- | --- |
| Enabled | when the performance throttle's `max shadow casting objects` (+56, an int) > 0. The per-view budget is `floor(that count × structure bsps[camera BSP].max shadow count scale (+136, 0 → 1))` (`[tag]` 4 in `globals\defaults\default`, §12); objects are prioritised by distance (`CalculateDistanceThrottles`). |
| Candidates | root objects in the visible list flagged as shadow casters whose shadow fade byte > 0, except the view's own unit in first person. |
| Blob instead of map | type 4, **or** the object's BSP entry has flag bit 15 `make all shadows blob` (`[tag]` 95 of 281 BSP entries) and the object's radius < 10 wu. Blobs are skipped entirely when throttle flag 8 is set. `lightmap shadow mode = blur` objects use `render_ambient_apply` (an ambient-occlusion style darkening from the model, X 0x83A9CEC8, not read). |
| Light direction | the state's **shadow direction**: `s_lightmap_sample::calculate_shadow_direction` (X 0x83AE5680 / M 0x1408E6D50): the analytic light's direction (or the direction from the sample point to a positional light), flipped to up if it points below the horizon, weighted by its brightness against the vMF lobe-0 direction, normalised and negated. In a BSP with a sun and a pure air-probe sample it is replaced by `Lbsp +36`; when the sample says the object is sun-lit (current sun visibility > 0.2) it is pulled toward the sun direction. Finally, in the object's up-frame for upright units, `z = −abs(z)` and `z ≤ −0.4`: **a shadow always falls downward, at most about 66° from vertical**. Zero vectors fall back to straight down. `[read]` M 0x1408A7D10 |
| Sun weight | `min(1, sun visibility / 0.95)` when the sample's BSP has a sun, else 0: passed to the apply so the shadow is stronger in sunlight. |
| Map size | `resolution scale = projected sphere diameter in pixels × throttle +60 / a global`; shadow mode by scale (`CalculateShadowMode` X 0x83A99550): cinematic or screenshot → mode 3; `requires shadow bounds visibility test` objects → 9; scale ≥ 0.9 → 8 (scale halved); 0.4–0.9 → 7 (scale 0.5); ≤ 0.4 → 1 or 0; blob → 10 with scale 0.13. Pixels = `clamp(scale × 512, 16, 512)` rounded up to a multiple of 8 (`compute_shadow_resolution_pixels` X 0x83A9E078). `[read X]` |
| Generate | the object hierarchy (children included unless `model.flags` bit 11 `no child objects in lightmap shadow`) drawn with entry 13 `shadow_generate`, z-mode 3, cull 2, depth bias 0.01 / slope 1.414; the imposter model is used for distant objects unless `object.flags` bit 25. Blurred through explicit shader 85 into the variance target (`shadow_variance`, round 1 §1.2). `[read X]` X 0x83A99FA0 |
| Apply | a screen-space volume around the object with the explicit shader of the mode (modes 0–12 → 76, 79, 77, 78, 161, 162, 53, 84, 84, 87, 86, 181, 182: the table at X 0x8225D898, and the same thirteen values at M 0x141B71328 per the helper of §3.4), vertex type 16, stencil-limited, writing the **shadow mask** green/blue channels (colour-write mask 6), or red with blend mode 13 for the sun-weighted part. So an object shadow lands on structure *and* on other objects alike, as a reduction of direct light when those pixels are lit in stage 11 (round 1 §3.5: `shadow_mask.g`). `[read X]` X 0x83A9ACE8 |

For a still picture: one shadow map per casting biped / vehicle, light
direction from the rule above, result multiplied into the direct term. With
no object shadows drawn the mask must read g = 1, b = 1.

### 3.3 Sun shadows on objects; shadows from dynamic lights

- **Sun (floating) shadows**: objects are rendered into the cascades with the
  static shadow geometry (round 1 §3.8) and read the cascade result through
  the same `ps_floating_shadow_*` constants as structure (§2.6). Models are
  included when in range of a cascade (`TestObjectCascadeVisibility` X
  0x83A97920; `model.flags` bit 12 `should include model in floating shadow`
  exists — its reader was not traced).
- **Sun occlusion per object**: `c_sun_visibility` (X 0x83AFE7D8…) is alive
  on the sampling side in MCC — `BatchOcclusionQuery` (M 0x1408BB070) is
  called from `object_refresh_lighting` and `c_geometry_sampler::sample`
  when the sample's sun half is −1. Round 1 found the *issue* call
  (`GenerateOcclusionQuery`) missing from MCC's `c_player_view::render`;
  whether the batched queries are ever resolved in MCC was not followed.
- **Dynamic-light shadows**: §8.

### 3.4 Cloud shadows and SSAO in MCC (carry-over, re-checked by a second method)

*Helper-derived.*

**SSAO and cloud shadows: not drawn — in either build**

Rows are `[read]` unless marked.

| Check | SSAO | Cloud shadows |
| --- | --- | --- |
| 360: does the draw function have a caller? Raw scan of all 17,777,648 code words for `b`/`bl`, of every segment for the address (only `.pdata`), for `lis`+`addi`/`ori` pairs | `c_render_ssao::render_ssao` 0x82BAF918: **none**; `s_ssao_definition::get_global` 0x83A6EA20: none | `RenderCloudShadowsToShadowMask` 0x83A9E388: **none** (`ShouldRenderCloudShadows` is called only by it); absent from the callees of `render_fullscreen_shadow_buffer` |
| MCC: every use of the explicit table — `get_explicit_shader` M 0x1408A9CF0, 7 accessors, all call sites traced to an index (79 calls of `set_explicit_shaders`, 8 pass-through wrappers) | 97, 98, 154 never requested | 75 never requested |
| Non-immediate indices outside UI, all resolved | `sub_1409CC650` = 207, `sub_140EB4FA0` = 55; shadow-apply table M 0x141B71328 = 76, 79, 77, 78, 161, 162, 53, 84, 84, 87, 86, 181, 182; decorators 47, 70–73, 82, 203; GPU particles 27; the rest are constant pairs | same |
| MCC strings (114,844) | `render_ssao.cpp` has one assert (tag version); the draw function's `VALID_INDEX(ssao_type…)` and `"mask generate"` are absent | no `current_scenario` assert in `render_lightmap_shadows.cpp` (19 records) |
| MCC globals | SSAO mode toggle M 0x145538498 is read only by its own toggle | `render_cloud_texture` (M 0x1424982B1) has one reader, the gel-texture setter M 0x1408990D0 (360 has two; the other is `ShouldRenderCloudShadows`); its datum M 0x1424982B4 is −1 with no writer |
| Tags / source | tags present; `pc` branches return constants `[source]` | tag present; body under `#if defined(xenon)`, else returns 0 `[source]` |

Unproven: UI quad paths take the index from a draw struct (+0xD0, default 2; M 0x1408C7280, 0x140998790,
0x14099A0F0, 0x14099A5A0) — one UI quad, not these passes. The retail MCC DLL was not read.

## 4. Sky object

`c_object_renderer::submit_and_render_sky(mode, user)` X 0x82A12848 / M
0x1408F7BC0 `[read]`. In each mode it pushes a visible-items marker, adds the
view's sky object (the object index cached in the visibility collection;
`sub_1407803E0`) to the visible list, renders, and pops. There is **no sky
entry point, no depth-range or far-plane trick, no viewport change and no
special shader**: the three modes call the same visible-object loop
(`sub_1408F3870(pass, allow_transparents, mask, flags, …)`) that ordinary
objects use.

| Mode | Where (`c_player_view::render_albedo` M 0x1408B7900 etc.) | Calls, MCC | State |
| --- | --- | --- | --- |
| 0 | albedo stage, **after** structure and objects, before shadowed transparents and decals | `adjust_sky_object_position` (M 0x1408F47C0), then the loop with pass 0 — byte-for-byte the call `c_object_renderer::render_albedo` makes | whatever `setup_states_for_pass(0)` left for the objects just before: z-mode 0 = **depth test and write** (compare `GREATER_EQUAL`: MCC runs reversed-Z, the flag byte at M 0x14246E7E4 = 1), cull mode 2, both G-buffer targets written. The sky therefore writes depth at its modelled distance and is hidden by nearer geometry by the ordinary test. |
| 1 | static lighting, last (after objects and structure) | identical to `c_object_renderer::render_static_lighting`: z-mode 1 (**test, no write**), colour writes on, cull 2, `setup_default_lighting(forced or no lightmap)`, loop with pass 2 | opaque sky parts draw with the object rule of §2.7 → `static_probe`, lit by the **cleared** sample (§2.2: skies are never sampled) — i.e. only their self-illumination shows, which is what sky materials (`srf_constant`, `srf_ca_skybox*`, round 1 §4.2) output. |
| 2 | transparents, first | loop with pass 7 and flag 0x80 (transparent parts only), then `c_transparency_renderer::sort` / `render(1,1,0,0)` | the sky's transparent parts (clouds, sun cards) are sorted and drawn **before** the level's own transparents are queued. |

- `setup_states_for_pass(0)` (M 0x140858BF0) sets z-mode 0 and cull mode 2
  unless the wireframe debug toggle (byte at M 0x1454FEA91, which switches the
  fill mode through `sub_140857C50`) is on. The z prepass does not change
  this: the albedo stage still tests and writes depth, and the sky is not in
  the prepass. z-modes (M 0x1408586D0): 0 test + write, 1 test only, 2 off.
- Position: round 1 §4.2 (`If sky attaches to camera` + `Sky parallax
  percent`); no scale.
- Not casting, not receiving: a sky is not sampled (§2.2), is not in the
  shadow passes (only root objects flagged as casters are), and round 1 §5.3
  covers fog on it.

## 5. Reflections for objects

- Per-object engine cubemap: `c_dynamic_cubemap_sample::search_for_cubemap_sample`
  (X / M 0x1408A95B0) runs at every lighting resample and stores a sample in
  the state (+616), blended over time. It feeds material externs 26 / 27
  only (round 1 §9.2). `[tag]` no `material_shader` in the kit uses those
  externs (round 1: 0 of 457 with a non-zero `bitmap extern mode`) and
  `cluster cubemaps` / `scenario.cubemaps` are empty, so **the value is
  computed and never sampled**. This holds for object materials because the
  tally was over every material shader, not over structure materials.
- `reflection_map` is an ordinary bitmap parameter of the `material` tag.
  `[tag]` kit-wide (all 6,977 `material` tags, `find` over `material
  parameters[].parameter name` joined with `…/bitmap`): 2,089 materials have a
  `reflection_map` parameter; 1,976 set a bitmap, 113 leave it empty (the
  shader's default bitmap applies); 147 distinct bitmaps. Most used:
  `shaders\default_bitmaps\bitmaps\default_cube` (299 with both path
  spellings), `environments\shared\textures\cubemap\wraparound_sky_cube`
  (175), `objects\bitmaps\reflection_maps\brushedmetal_reflection` (156),
  and per-level authored cubes (`levels\dlc\textures\ca_highrise\…_cubemap`,
  `…\ca_port\…`). In a level it resolves to **the same bitmap as in the
  single-object preview**: no level, BSP or cluster override exists.

## 6. Decorators in a level

*Helper-derived; the packed-placement layout was spot-checked first-hand (M 0x140155830).* In §§6–7 everything is `[read]` unless marked. `S` and `k` are defined in §6.3. The "simple lights" the decorator shader adds are always zero in MCC (§8.4), and the per-placement light needs the same surface sampler as objects (§2.5).

### 6.1 Decorators: scenario placements to runtime blocks

**Rebuilt at every BSP connect, never stored.** `structure_bsp_connect_to_scenario_resources_locked` (X 0x82DEDFC8 / M 0x14015A0E0) calls `structure_bsp_build_decorators_from_scenario` (X 0x82DEE300 / M 0x1401572A0) unless `sub_14006FE10()` (constant 0 here). Read in MCC only (the 360 one does not decompile). A function-pointer gate `sub_1408A9A50` can skip it; not resolved.

| Step | Rule |
| --- | --- |
| Tag load | `scenario_decorator_block_postprocess` (X 0x833DED70 / M 0x140450370): a zero-length global axis resets all three to identity; with load-context flag bit 0 every placement's bsp, cluster and block index = −1. |
| Per set | sbsp `decorator sets` (+684) and cluster `decorator groups` (+68) are emptied first; only `decorators[0]` (+1936) is read. A set is skipped if its `decorator set` or `Base` model is unresolved. `B` = clamp(dctr `cull block size` +152, 0.5, 100). Model bounds from `Base` `compression info[0]`: flags&5 = 1 → floats at +4 = x min/max, y min/max, z min/max; flags&5 = 5 → min = floats +20..+28, max = min + floats +4..+12. `c` = centre, `R` = half diagonal. |
| Adjust | Needs `type index` < dctr `decorator types` count and `types[t].mesh` (+4) < Base `instance placements` count. `s_decorator_placement::adjust` (X 0x833DF3D8 / M 0x140450690), in place: flag bit 1 set → position ← `original point`, scale ← float at +60; else both saved there. Then position += rotation·instance `position`; position = `global offset` + x·`global x` + y·`global y` + z·`global z`; scale = clamp(scale × instance `scale`, 0.001, 5); bit 1 set. |
| Cluster | leaf = `bsp3d_test_point` on the sbsp collision BSP; on a miss retried at position + n·0.05·(rotation·up), n = 1..4. cluster = sbsp `leaves` (+132)[leaf]. No leaf: not taken. |
| BSP | Taken when the stored bsp index is −1, this BSP, or a bit of scenario BSP `cloned bsp flags` (+284); else "duplicated" warning. The first BSP connected that contains the point owns it. |
| Blocks | Per (set, cluster) a 3-level grid; `D` = 31 with dctr flag bit 3 `more strictly respect block size`, else 10. On the x range of the cluster's placements: n = clamp(ceil(range/B), 1, D), cell = max(range/n, 1e-4), index = clamp(floor((x − min)/cell), 0, n − 1). Repeated on y inside each x slab (that slab's y range), then z inside each (x, y) cell. One block per non-empty cell, appended in placement order; one set per block; no count cap (16-bit). |
| Buffers | One instance vertex buffer per set with placements (sbsp +696), 16 bytes each; blocks take consecutive ranges in cluster, then block, order; placement order inside a block. One sbsp `decorator sets` element per such set. |

Placement (80 bytes): `position` +0, `type index` +12, `motion scale` +13, `ground tint` +14, `flags` +15 (bit 1 = adjusted; 0 in kit tags `[tag]`), `rotation` +16, `scale` +32, `tint color` +36 (linear), `original point` +48, `original normal` +60 (x overwritten by adjust). **The code's last 8 bytes differ from the definitions JSON** (long `bsp index` +72, shorts +76, +78): the code uses shorts +72 bsp, +74 cluster, +76 block, bytes +78/+79 grid scratch. `[tag]` kit values there are stale; treat all as −1.

Runtime block (`decorator_runtime_cluster_block`, 60 bytes):

| Off | Field | Value |
| --- | --- | --- |
| +0, +2, +3, +4 | count, `decorator set index` (into sbsp `decorator sets`), buffer index, byte offset | |
| +8, +24 | `position bounds min`, `size` | AABB over placements of position + AABB(8 model-bounds corners × scale, rotated); size = max(max − min, 1e-4) |
| +20, +36 | sphere radius, centre | Start from the placements with min/max x (A, B) and min/max y (C, D), r = R·scale: the larger of \|B − A\| + rA + rB and the CD span gives radius = span/2, centre = A + ((rB − rA)/\|AB\| + 0.5)(B − A). Then grown per placement: q = position + scale·c − centre, e = scale·R + \|q\|; if e > radius: new = (radius + e)/2, centre += q·(e − new)/\|q\|. |
| +48 | `model start index` | MCC only, after lighting (M 0x140885E00, unnamed): when dctr `render model instance name valid count` (+76) > 1 the block's placements are sorted by mesh; start[j] = first placement with mesh > j. |

Packed placement, 16 bytes (`compress_placement` X 0x82DF2500 / M 0x140155830): bytes 0–3 = (position − bounds min)/size clamped, x·2047 (bits 0–10), y·2047 (11–21), z·1023 (22–31) · 4 = sun amount (from lighting) · 6 = `motion scale` · 7 = `types[t].mesh` · 8–11 = w, k, j, i of rotation × √clamp(scale, −5, 5), each round(v·127/√5) clamped ±127 · 12–15 = before lighting tint^(1/2.2)·255 (r, g, b) and `ground tint`; after, lit colour RGBk.

`[tag]` `z11_valhalla_decorators`: 8 sets (largest 20,161; 26,748 in all), global axes identity, offset 0; type, motion (0 on rocks), ground tint, scale (0.61–1.62), tint and rotation all vary. The loose sbsp has `leaves` (1,423) and `raw_resources[0].raw_items.collision bsp[0]` (2,210 bsp3d nodes): the cluster lookup can be redone.

### 6.2 Decorators: baked light

**Computed at load, not stored.** `s_decorator_lightmap_sampler::initialize_for_new_structure_bsp(mask)` (X 0x83A72AC8 / M 0x1408847D0) → per active BSP `structure_bsp_light_decorators_from_scenario` (X 0x83A72BE0 / M 0x140885A70): in every cluster without flag bit 4 `decorators are lit` (+36), each packed placement goes through `light_placement` (X 0x83A730B8 / M 0x140884890, MCC: disassembly).

| Item | Rule |
| --- | --- |
| Inputs | `lit` = `c_structure_renderer::lightmaps_available(bsp)` (M 0x14088C200: lightmap BSP data present) && `g_light_decorators` (= 1); `desaturate` = scenario BSP flag bit 14 `do not desaturate decorators` clear; `sun_min` = scenario BSP `decorator sunlight minimum` (+140). |
| **No lightmap** | colour = lerp(tint, 0.3, g) (g = ground tint/255), light = 1, sun mask = 0 (byte 4 = `sun_min`·255). |
| Samples | 10 rows (point in model bounds 0..1, direction, length) by dctr `light sampling pattern` (+98): tables M 0x141B682C0 (`ground default`; row 0: (.5,.5,.9) → (0,0,−1) × 2.8) and 0x141B683E0 (`hanging`). Start = placement transform of the point; ray = rotation·direction × length × R × scale. With dctr flag bit 1 a ray from the model centre to the start must first be clear. |
| One sample | `c_geometry_sampler::sample` (X 0x8338D1C0 / M 0x1404F4660; `[read X]` callees only): Havok ray; at the hit, the render triangle's lightmap UV → `sample_lightprobe_textures` (dual VMF, converted to SH), `ScenarioLightmapSampleAnalyticScalarOnly` (sun mask), `sample_diffuse_textures` (surface colour), normal. |
| Sum | weight w = 1/(\|hit − position\| + max(0.3·R, 1e-4)); samples whose three DC terms are all ≤ 0 are dropped. No sample: normal = up, surface colour 0.5, SH = **red DC 0.5 only** (both builds). |
| Light | per channel `ravi_order_3`(mean normal, ΣSH)/Σw; when `desaturate` and dctr flag bit 4 `do not desaturate` is clear, all three = max(mean, 0). |
| Pack | colour = lerp(tint, mean surface colour, g) × light; K = floor(clamp(max, 0, 31.75)·8 + 1)/8; bytes 12–14 = colour·255/K, byte 15 = K·8; byte 4 = max(`sun_min`, Σ(sun mask·w)/Σw)·255. |

`[source]` `decorators.fxh`: light = `UnpackRGBk`(colour) + simple lights; if sun byte > 1: += (\|dot(sun_dir, normal)\|·0.75 + 0.25)·(byte/255)·sun_color·rgb/maxcomp(rgb); pixel = texture × light, alpha clip, `PackRGBk`.

### 6.3 Decorators: draw

`c_structure_renderer::render_decorators` X 0x82A9ADF0 / M 0x1408FA170, stage 5, skipped by throttle flag 0x2000.

| Item | Rule |
| --- | --- |
| Before | Runs only if throttle `decorator fade dist scale` (+8) ≠ 0. Simple lights: ≤ 8, 5 vectors each, ids 0x480000 / 0x480001 (`sub_1408B01F0`); `c_blur::setup_decorator_constants` (M 0x1408F99F0: ids 0x480029, 0x48002A). |
| State, scales | z mode 0 (test + write), colour write 15, blend 0, stencil mode 9; wind constants (round 1 §9.3). f = `rasterizer_camera_get_fov_pixel_linear_scale` (M 0x140849A30) = max(0.001, tan(fov/2)·0.5·(1280/view width + 720/view height)); `S` = fade dist scale / max(0.785, 1.718673·f); `k` = 1/√f. No MCC setting enters. |
| Per (BSP, cluster) | Sun (ids 0x17000C / 0x17000D): default direction (0,0,1), intensity 0; with `Lbsp` flag 0x200: direction = −(Lbsp +36), intensity = mean(Lbsp +48..+56)/π on all three; w = 1/max(dir.z, 0.001). |
| Block cull | dist = \|centre − camera\|. Culled when dist > (1 − `early cull` +148)(radius + S·`end point3` +232) (end 0 → never), or the centre fails the visible-cluster test `sub_14079FA10` (not read). |
| Per set | Explicit shader [47, 70, 71, 72, 73, 82, 203][`render shader`], vertex type 15, entry 0; ids 0x490003 ← dctr +100, 0x490004 ← +116, 0x4A0000 ← +132; cull mode 1 if `render two sided` else 2; `texture` on slot 0. |
| Per block | Instance stream = the set's buffer at the block's byte offset; id 0x490000 (2 vectors) ← block +8 (`instance_compression_offset` / `_scale`). |
| LOD | e_n = S·`end point n` (+184 + 16n), s_n = S·`start point n` (+180 + 16n). e_0 = 0 → LOD 0 plain. Else first n with e_n > dist (none → nothing); fade = 1 − clamp((dist − s_n)/(e_n − s_n)); draw LOD n; if dist > s_n and n < 3 also LOD n + 1, same fade, inverted. A LOD draws only if its model reference is set. |
| Decimation | LOD 0 with dctr flag bit 2 only: d = dist − S·`decimation start distance` (+160); p(x) = clamp(max(x, 1e-10)^(−0.667·`decimation speed` +156)·k); a = min(1, max(p(d), `decimate to`/100)); b = min(a, p(d + 10)). |
| Draw | `c_decorator_lod_renderer::render` X 0x82A855A8 / M 0x1408F9E20: N = model `meshes[instance mesh index].subparts[0].index count`, n = int(N·a); id 0x490002 = (N, n, N·b, 0.5/max(1, n − N·b)); nothing if n ≤ 2. **D3D11 `DrawInstanced`(n, instances, first vertex = mesh × N, first instance), triangle strip, non-indexed**, one call per mesh range of `model start index` (vertex buffer 0 holds N strip-ordered vertices per mesh). |

## 7. Decals

*Helper-derived.*

### 7.1 Decals: scenario element to geometry

| Step | Rule |
| --- | --- |
| Select | `DecalManager::InitializeForNewStructureBSP` (X 0x830B6668 / M 0x14025D6D0): each `decals` element (+920) whose manual-BSP `flags` (+16) are 0 or meet the active mask → `CreateFromScenario` (M 0x14025C250): max 2,048; palette entry must resolve. Geometry is built by the first `RenderDecals` after the Havok world exists (`ReInstanceStaticDecals` M 0x14025E2A0). |
| Input | `ScenarioDecalToDecalInput` (X 0x830BBDC0 / M 0x14025F280): matrix from `rotation` (+20). Origin = `position` (+36) + 0.1·up; **projection direction = −up**; orientation = the matrix's left row; `scale x/y` (+48), `cull angle` (+56), flag bit 0 `force planar`. Tag load `[read X]` 0x82E607B8: `scale y` 0 → `scale x`. |
| Ray | `ProcessProtoDecal` (X 0x830BAF88 / M 0x14025DB30, MCC: disassembly): Havok ray 1 wu along the direction, then 1 wu the other way ("flipped"). No hit: no decal. P = hit point, N = hit normal. |
| Size | \|scale x\| or \|scale y\| < 1e-4 → (1, 1). **Every `decals[]` entry of the system makes one decal**: radius = min + (max − min)·(rand() % 100)/100 (`radius` +76); half extents (hx, hy) = radius × scale. |
| Sprite | Bitmap = the material's first postprocess texture, `sequences[0]`: i = rand() % sprite count; if decs `random sprite index bounds` (+24) min + max ≠ 0: i = i % (max + 1 − min) + min. UV rect = that sprite's bounds. Rotation is random only for inputs without orientation (effects) with decs flag bit 0. |
| Quad | `BuildDecalGeometry` (X 0x830BA518 / M 0x140259FD0) builds nothing in a sandbox (Forge) game and needs the material's postprocess definition. hx·hy < 0.0006, decs flag bit 1 `force planar`, or the placement flag → `BuildCheapQuadGeometry` (M 0x140259960): P + N·`depth bias`, corners ±hx·left ±hy, two triangles, unclipped. |
| Triangles | Ray hit an object: its collision-model surfaces, if `IsObjectOKToDecal` (`CollectBSPTriangles` M 0x14025B040). Otherwise `CollectHavokTriangles` (X 0x830B86F8 / M 0x14025B860): sphere of radius √(hx² + hy²) at P against the static environment bodies (structure and instance collision), ≤ 512 shapes, ≤ 3,333 points. **Collision triangles, not render geometry.** |
| Cull angle | Kept when acos(triangle normal·N) in degrees < cull angle (placement value if \|v\| > 1e-4, else `decals[i].cull angle` +104). |
| Clip | `ClipAndSubmitMesh` (X 0x830B9398 / M 0x14025A790): box at P, ±left by hx, ±(tangent ⟂ N and left) by hy, **±N by min(hx, hy)**; each triangle clipped to the 6 planes and fanned. MCC accepts while queued + 3n < 16,384 (360: 2,048). |
| Bias | `SubmitPolygonFan` (M 0x14025FEE0): vertex = point + N·bias; bias = `decals[0].depth bias` (+108), or scenario `decal depth bias override` (+968) when > 0; negated when flipped. |
| UV | `SetupTriangle` (X 0x830B9858 / M 0x14025F3C0, MCC: disassembly), per triangle of normal n: U = norm(n × tangent) (or n × left), V = norm(U × n); s = 0.5(dot(v − P, U)/hx + 1), t likewise with V, hy; uv = rect min + rect size·(s, t), clamped to the rect. |
| Vertex, fade | MCC 36 bytes: float4 position, half2 uv, short4n normal, short4n tangent. No fade read for static decals; the draw sets only id 0x740000 = max(decs `material shader fade time` +12, 1e-4). |

### 7.2 Decals: draw

`DecalManager::RenderDecals(post)` X 0x82A46458 / M 0x14025EC50: z mode 6 (test, no write, biased), cull mode 1, target 1 = normal buffer, colour write RGB / RG on targets 0 / 1, separate alpha blend 5, stencil mode 10. Systems draw in allocation order, unsorted. `DecalSystem::Render` (X 0x82ACCE48 / M 0x14025E860) draws when `post` equals `decals[i].flags` bit 0 `render in transparents pass`: alpha blend = material `alpha blend mode` (+68); `material_submit(decals[i] material +8, vertex type 4 flat_world, or 0 world with hidden flag bit 1, entry 0, pass 8)`; triangle list, stride 36. Albedo-stage decals blend into albedo and normal, then are lit like the surface beneath; `post` ones draw unlit.

`[tag]` 54 `decal_system` tags used by 4 `*_decals` children (313 decals; `ca_gore_valley_decals`: 13, scale 0.5 × 1, cull angle 0): each has 1 `decals[]` entry and no decal flag (all albedo stage); blend alpha_blend 40, multiply 13, opaque 1; shaders `decals\base` 33, `base_alpha_normal` 16, `normal` 3, `base_alpha` 2; radius 0.05–0.6.
**Trap:** those files use **6 different embedded layouts** (old 12-bit `flags`, extra `distance fade range`, missing `decal scale override` / `random sprite index bounds`); only 2 match the 44-byte definition the code reads. Read by field name.

### 7.3 Other static decal sources

The zone-switch hook (X 0x82C48F58) creates nothing `[read X]`. Effects feed the same queue only while they play (`event_create_decal_system` X 0x82F1CE58, `[read X]` name only). Mesh decal parts are authored geometry, not DecalManager: `c_object_renderer::render_albedo_decals` M 0x1408F50D0 draws object parts in pass 1 (entry 0) with stencil mode 29, after `RenderDecals(0)`.

## 8. Lights

*Helper-derived; the Dynamic-only test (§8.2 step 1) was spot-checked first-hand.* "M asm" = the MCC function does not decompile and was read from disassembly. "First report" = round 1.

### 8.1 Inventory

| Source | Where | At runtime | Kit `[tag]` |
| --- | --- | --- | --- |
| `stli` instance, Dynamic | `sbsp.structure lighting_info` (+52) → `generic light instances` (+16, 96 B) → `generic light definitions` (+4, 456 B) | light datum (§8.2–§8.4) | 1,516 in 108 tags (not `cinematics\`) |
| … Analytic | same | analytic term of static lighting (§8.5) | 173 in 68 tags |
| … Static | same | nothing | 40,745 |
| `stli` `screen space light shader override` (+28) | | no reader in the paths read | 0 tags |
| sbsp marker lights | `markers` (+468: rotation +36, position +52), `marker light palette` (+480, `ligh`), `marker light palette index` (+492) | X 0x84AC62C0 / M 0x140E61C80 `[read]`: a light at each marker with a palette entry | palette empty in all sbsps |
| Structure cheap lights | `clusters[].cheap light marker refs` (cluster +80) → `sbsp.cheap light references` (+1404: marker, `gldf`) | **dead**: X 0x82B3C4F0 / M 0x1408AFCC0 fills a 120-entry list that nothing draws (X `render_cheap_screenspace_lights_from_draw_list` 0x83AC8B38 has no caller; M: no other reader of the count) `[read]` | empty in all sbsps |
| Light rigs | `scenario.scriptable light rigs` (+1972: name, `lrig`): per-object VMF/fill override + directional `light`s | only by hs functions (callers of `ApplyLightRigInternal` X 0x8398B5D0) `[read X]` | 0 entries, 0 `light_rig` tags |

The scenario has no light placement block (field list read).

### 8.2 How a Dynamic instance becomes a light

`lights_initialize_for_new_structure_bsp(mask)` X 0x84AC46B0 / M 0x140E62590
`[read]`: per activated BSP, marker lights, then each `stli` instance through
`lighting_info_light_place_instance` X 0x84AC5D78 / M 0x140E61790 (M asm):

1. Rejected unless `light mode` (+40) = 0 and `Light Definition Index` (+16)
   is valid.
2. An in-memory `light` tag `structure_light_<id>_<cinematic>_-1` is found or
   created, the definition's `Midnight_Light_Parameters` (def +8, 420 B = a
   whole `light` tag) copied into it, and the instance's `runtime definition`
   (+24) set to it (X 0x84AC5A68, inlined in M). Hence unset on disk
   (`[tag]` both tags of §8.7).
3. `light_new_unattached` (X 0x84AC5010 / M 0x140E5F960): position `origin`
   (+44), **forward = −`up` (+68)**, **up = `forward` (+56)** (cross(−up,
   forward), or (0,0,1), when they are not perpendicular), scale 1, light
   index, shadow-geometry checksum, datum flag 0x80.
   `[tag]` Warhouse sun instance `up` = (−0.594, −0.797, 0.110);
   `Lbsp.floating shadow light direction` = (0.594, 0.797, −0.110).
4. Colour = `Light Color` × `Intensity` function, re-evaluated each tick over
   the light's age (`light_update_state` X 0x84AC6788 `[read X]`).

The instance's `fade out/start distance` (+80/+84) are read neither here nor
by the draw list. Postprocess (X 0x831DDDF0 `[read X]`): a Point definition
gets `Shadows` = Off.

### 8.3 Per-view selection

Stage 0 of `c_player_view::render` `[read]`: lists cleared; if
`render_dynamic_lights_enabled` (M byte 0x14246E6B9 = 1)
`MidnightLightParfait::BuildLightDrawList` X 0x82A3A098 / M 0x1408DB880.

`BuildLightDrawList` `[read]`: nothing when throttle flag `disable dynamic
lights` (bit 17). For each light of the view's visible-light list (X: ≤ 800):
- drop `Cinema Exclude` (+196) in a cinematic, `Cinema Only` (+195) outside;
- a **Spot from `stli` that is not (`Screenspace Light` On, `Shadows` Off)
  needs the BSP's `Lbsp`**: without one it is skipped; with one,
  `Lbsp.structure light instance data[j]` (+952) → mesh of `Dynamic Light
  Shadow Geometry` (+736) → `light instance data` (+940) checksum = prebuilt
  shadow/receiver mesh (`[tag]` m60 `20_infinity_causeway`: 555 / 0 elements:
  none);
- `AddDatumLightToDrawList` X 0x82A27E10 / M 0x1408DAE80 `[read]`:

| Rule | Value |
| --- | --- |
| Rejected | \|r\|+\|g\|+\|b\| ≤ 1e-4; radius or outer cone ≤ 1e-4; list full (**500**) |
| Class | screen-space = Point always, else `Screenspace Light` (+192); otherwise "forward" |
| Distance | `d = \|camera − light\| × camera LOD scale × S` (S ≥ 1, per class); d = 1 in a cinematic |
| Fade | near/far = `Camera Distance Fade Start/End` (+104/+108), × the class's fade scale when > 0; far = 0 with max > 0 and S > 1 → 130/150. Kept when far = 0 or far > d; colour × (1 − (d − near)/(far − near)) past near |
| S | after drawing (`CalculateDistanceThrottles` M 0x1408498C0): count > 2·max → ×1.1; > max → ×1.01; < max − 1 → 0.99·S + 0.01 |
| Throttles | `perf` entry: `max forward dynamic lights` +36, scale +40, `max screenspace dynamic lights` +44, scale +48. `[tag]` `default_mp_big` entry 0: 1, 1.0, 20, 1.0 |
| Order | visible-list order; no priority sort |

`MidnightLightFromDefinition` (X 0x83AE3488 / M 0x1408DD5A0) `[read]` reads
these `light` fields: `Light Type` (+8; **Area and Sun become Point**);
colour lerped to `Target Color` (+376) by `Interpolation Function`; `Lighting
Mode` (+60); attenuation start (+64, ≤ end), end (function +68); inner cone
(+120, degrees, ≤ outer), outer cone (function +124); `Cone Projection Shape`
(+160); `Shadows` (+190), near / far / bias (+164/+168/+172), `Dynamic Shadow
Quality` (+188, cinematics only); `Ignore Dynamic Objects` (+193); `Cinema
Objects Only` (+194); specular / diffuse contribution (+198/+199); gobo
(+200) with rotation, aspect, tile, repeat, offsets; `Light Channels` /
`Shadow Channels` (+388/+392). Not `Specular Power/Intensity` (+112/+116)
or `Shadow Color`.

### 8.4 Drawing

Stage 13: `RenderScreenspaceLights` → `MidnightLightParfait::Render` X
0x82A0A3F0 / M 0x1408DDA00 `[read]`; targets read-only depth + accumulation
(M 9 / 12); positive-colour lights in list order, then the rest (negated,
other blend). `RenderIndex` X 0x83ADE708 / M 0x1408DE150 (M asm):

| Runtime light | Path |
| --- | --- |
| Point | screen-space, icosahedron of 1.1 × radius |
| Spot, screen-space **or** `Lighting Mode` ≠ Artistic | screen-space, dual-cone volume; shadow map first if shadowed (`RenderSpotlight` X 0x83ADEC20 / M 0x1408DEFC0, M asm) |
| Spot, not screen-space and Artistic | forward: `RenderSpotlightInternal` X 0x83AE0488 / M 0x1408DFB40 redraws structure (`render_lights(5, Light Channels)` M 0x14088D640, or the prebuilt receiver mesh) and objects (unless `Ignore Dynamic Objects`) with pass 5 (entry 25 `midnight_spotlight`) |
| Directional | forward: shadow map if shadowed, then structure and objects pass 5 (M 0x1408DDC90) |

Screen-space pass `RenderSSLightInternal` X 0x83AE2910 / M 0x1408DE5C0
`[read]`, `[source]` `explicit_shaders\lighting\gobo_specular.fx`:
- stencil volume with explicit 52 `shadow_geometry` only when the volume's
  estimated screen area ≥ 12,000 px; else depth-tested front faces;
- explicit **187 `gobo_specular`** (Artistic) or **204
  `point_physically_correct`** (radius √(max c / π), intensity / π);
  technique = gobo·1 + shadow·2 + spot·4 + specular·8;
- samplers 0 depth, 1 albedo, 2 normal, 3 specular curve (rasterizer globals
  texture 6), 4 gobo; 14 vectors `ps_screen_space_light_constants` (M id
  0x940000); colour × exposure.
- **Only the G-buffer is read: structure and objects are lit alike and light
  channels do nothing.** Channels act in passes 3, 5 and 6 only: an instance
  draws when its `Light Channels` (sbsp instance +56) and the light's are
  both 0 or intersect (`draw_visible_structure` M 0x14088BAD0).

Shadows (`RenderShadow` X 0x83ADE8E8 / M 0x1408DED10, `RenderLightShadow` X
0x83AE11A8 / M 0x1408DE4E0) `[read]`: Spot and Directional lights with
`Shadows` On; one map per light, rendered just before it into the same
surface — **`shadow_1` 512²** (quality 2; M surface 4), or `shadow_0` 800²
(quality 3) for `Expensive` in a cinematic (M 0x140EB33D0 / 0x140EB3390; the
256² / 128² surfaces are not used by lights). Casters: the prebuilt Lbsp mesh
(explicit 52) plus objects, else structure + objects; 8-tap Poisson lookup.
No per-frame cap seen.

**Simple lights are dead in MCC.** X `build_simple_light_draw_list`
0x82997618 picks visible lights for the 8-entry list of `simple_lights.fxh`
(glass, decorators). M 0x1408AFFB0 only queries kill-cam and cinematic state;
the only write to the count (`c_lights_view` +0xD94) in the image is the
per-frame clear (immediate scan 0x140001000–0x141800000), so
`submit_simple_light_draw_list_to_shader` (M 0x1408B01F0 / 0x1408B01B0)
always sends 0 `[read]`.

### 8.5 The three modes

| Mode | Bake | Runtime |
| --- | --- | --- |
| Static (1) | everything `[inferred]` | none |
| Analytic (2) | visibility in the analytic map / per-vertex scalar (first report §3); each Lbsp instance names one light in `analytical light index` | no datum. `SetAnalyticLightConstants` M 0x14088AD70 → `GetAnalyticLightData` M 0x1408C2550 `[read]`: position `origin`, colour = (`Light Color` → `Target Color`) × `Intensity`, **degamma'd only for mode 2**, gobo rotated by the instance axes; used by the `…_analytic` entry points (first report §3.4) |
| Dynamic (0) | none `[inferred]` | light datum (§8.2–§8.4) |

`[tag]` m60 `20_infinity_causeway`: its Lbsp instances' `analytical light
index` values are 375 (216 instances) and 554 (239): the two Analytic
`stli` instances.

### 8.6 The structure_meta merge; flares and cones

`StructureMetadata::CopyDataToScenario(scenario, bsp)` X 0x82D85898 / M
0x1401622B0 runs for every `structure bsps[i]` with a `structure metadata`
(+32) at scenario load (M 0x14012B340, asm) and on tag reload `[read]`.
`StructureMetaDataMerger::CopyMarkers` X 0x82D85D40 / M 0x140162460 `[read X]`:
- `smet.Effects markers[k]` (76 B: name, rotation +32, position +48, `optional
  attached effect` +60) → a `scenario.cutscene flags` entry (+1224, 36 B: name,
  position +8, facing +20, `source bsp` +34); an `effe` reference also adds
  `scenario attached effects` (+672: flag index, effect), a `lens` reference
  `scenario attached lens flares` (+684);
- `smet.Light Cones[m]` (120 B) → a flag + `scenario attached light cones`
  (+696, 64 B: flag, `licn`, colour, size, intensity, intensity curve);
- `CopyObjects` adds `smet.Objects` as scenario object placements,
  `CopyAirprobes` the airprobes.

| Consumer | Rule `[read]` |
| --- | --- |
| Attached lens flares | `LensFlaresCreateScenarioAttachedLensFlares` X 0x82A706F0 / M 0x1408CF160, each frame in `effects_render` pass 1: flag's BSP active (M: and one player window) → white flare at the flag; flare path (stage 17) |
| A light's own flare | `light_submit_lens_flares` X 0x82AEBA18 / M 0x140E607A0: visible active light with `Lens Flare` (+404), at the light, in its colour |
| Light cones | `LightConeInstance::SubmitAll` X 0x82A121C0 / M 0x1403AE540, `effects_render` pass 1 unless throttle `disable light cones` (bit 10): flag's BSP active, sphere of radius \|size\| visible → transparent element; its callback (X 0x831F9D68 / M 0x1403AE0F0) draws the `licn` material with colour, size, intensity × curve(time), angle and far fades (`licn` +72…+84) `[read X]` |

### 8.7 Kit checks `[tag]`

| | Warhouse `ca_warhouse` | m60 `20_infinity_causeway` | Kit |
| --- | --- | --- | --- |
| `stli` instances | 363: 357 Static, 6 Dynamic | 555: 507 Static, 46 Dynamic, 2 Analytic | §8.1 |
| Dynamic | 6 Spot, screen-space, no shadow, 1 gobo | 46 Point | 822 Point, 694 Spot; all Artistic (→ 187); 15 forward Spots; 86 shadowed Spots; 69 gobos; 285 ignore dynamic objects; 530 with camera fade; **0 lens flares** |
| Analytic | 0 | 2 Spot, `Shadows` On | 81 Point, 85 Spot, 7 Directional; 6 gobos |
| `smet` Effects markers | 74 (62 `effe`, 12 `lens`) | 16 (15, 1) | 6,754 in 188 tags: 4,867 `effe`, 526 `lens`, 1,361 bare |
| `smet` Light Cones | 63 | 5 | 2,026 in 139 tags |
| Scenario attached blocks | 0 | 0 | 0 (filled at load) |

## 9. Cluster palettes: how `scenario cluster data` reaches the clusters

*Helper-derived; the dirty test was spot-checked first-hand (M 0x1403D22F0).* This answers round 1 open question 2 and **corrects round 1 §11**, which advised indexing `properties[cluster]` directly.

`structure_bsp_connect_to_scenario_resources_unlocked(scenario, bsp index, sbsp)` X 0x82DED448 / **M 0x14015A540**
(M from disassembly) `[read]`. Runs on every zone-set activation, for each
newly loaded BSP, from `scenario_modify_zone_activation_internal` M 0x1400A33A0 (360
`scenario_postprocess_new_bsps_after_zone_switch` 0x82C48D60) with the layer tree's root scenario; it edits the
in-memory sbsp.

| Step | Rule |
| --- | --- |
| Element | `scenario cluster data[bsp index]` (scenario +1424, 84 bytes); nothing written if index ≥ count. `scenario_postprocess` M 0x1401161A0 → `update_structure_bsp_slave_block` X 0x82E65AF8 / M 0x14012DD70 has already reordered and resized the block to `structure bsps` by the `bsp` reference |
| Dirty | `scenario_cluster_data_is_dirty` X 0x83126DC0 / M 0x1403D22F0: `cluster centroids` count (+20) ≠ `sbsp.clusters` count (+340), or `bsp checksum` (+16) ≠ `sbsp.import info checksum` (+48) (checksum skipped for a `local structure bsp`) |
| Truncate | the four property blocks (+36, +48, +60, +72; 4-byte `type`) are resized to the **centroid** count first |
| Match | clean: j = cluster index. Dirty: j = nearest centroid to the cluster bounds centre (centroids with a component ≥ 1.8e19 skipped; first minimum); j = −1 if any bound is FLT_MAX |
| Write | j valid and < count: cluster `acoustics` +28 = `acoustics[j].type` (−1 → `default acoustic palette` +32), `atmosphere index` +25, `camera fx index` +26, `weather index` +27 = low byte of `atmospheric` / `camera fx` / `weather properties[j].type`. Otherwise acoustics = default and **−1, −1, −1** |
| After | property blocks resized to the cluster count; `scenario.acoustics palette` (+1376) copied to the sbsp (+436); sound clusters (+1128) rebuilt |

`scenario_cluster_data_update` (X 0x83126F40, refreshes checksum and centroids) has no caller on 360 and no MCC
twin, so loose tags stay dirty.

`[tag]` 53 scenarios, 280 BSP rows, 1,567 clusters: **260 rows dirty** (checksum differs in all; centroid count ≠
cluster count in 110, zero centroids in 75). `m60_rescue` `00_peak`: 1 centroid, 5 clusters, camera fx
`[0, −1, −1, −1, −1]` → all 5 clusters get 0. Engine result ≠ `properties[cluster]` in 26 clusters (atmosphere) and
111 (camera fx), 9 scenarios. Against the loose sbsp (−1 / 0 / 0): camera fx becomes −1 in most clusters (so the
scenario default applies, not palette entry 0), weather −1 everywhere. **A previewer must run this rule.**

## 10. Effects and ambient things

*Helper-derived.* Marker effects, lens flares and light cones reach the scenario through the `structure_meta` merge of §8.6.

| Thing | Placed in | Created | Draws |
| --- | --- | --- | --- |
| `smet` marker effects | §8.6 → `scenario attached effects` | `EffectsSpawnScenarioEffects` X 0x82F05B88 / M 0x14036B3C0 (M asm): at BSP activation (M 0x140378340), then 16 per `effects_update` until all visited; flag's BSP active and no effect of that tag already at the point → `effect_new_unattached_from_markers` at the flag. Once per activation, no script | effect path |
| Effect scenery | `scenario.effect scenery` (+612); the tag is a bare `object` | with placed objects; `effect size scale` (+160) → object scale, default 1 (X 0x862D8070 `[read X]`) | its `attachments`. Kit: 98 in 12 |
| `_fx` / `_effects` child scenarios | 22 in kit: scripts (2,463 in 4), 57 cutscene flags, 17 scenery, 13 machines, 1 effect scenery, 1 crate | by script | nothing |
| Cheap particle emitters | `scenario.neuticles` (+1960), palette +1948 | re-added each update when the point's BSP is active (X 0x82BA5E08 `[read X]`) | Kit: 0 |
| Weather | `weather palette` (+1412), `weather dumplings` (+856), `fogg.Weather effect` | – | nothing: all empty in kit (first report §5.7) |
| Flocks | `scenario.flocks` (+1628, 84 B: `bsp` +6, flags +10) | at BSP activation unless flag `not initially created` (X 0x86097190 / M 0x1414F8A60 → `flock_place` M 0x1414F6A00 `[read]`); boids are creatures produced over time by the AI tick | Kit: 28 in 7 |
| Creatures (+1668), sound scenery (+564) | scenario placements | placed objects | Kit: 1; 9,901 (not drawn) |
| Performances | `scenario.thespian` (+2092) | at map start unless `not initially placed` (X 0x8620CB80 `[read X]`) | AI. Kit: 4 |
| Wind | `structure bsps[].wind` (+88) | – | **decorators only**: `get_wind_definition` (M 0x1416B3960) has one caller per build, `render_decorators`. Cloth has its own procedural wind (`cloth_update_wind` X 0x84ADD4D0, no tag `[read X]`; M cloth functions call no wind function); antennas use point physics (X 0x84C2C1C8) |
| Screen effects | `scenario.global screen effect` (+1820) | sampled per view | 2 scenarios; other `area_screen_effect` tags ride on objects/effects `[inferred]` |
| Interpolators (+1776), kill / safe-zone triggers (+1276/+1288), soft ceilings (+772) | | script / physics | not drawn |

## 11. AI and scripted spawns

*Helper-derived.*

- `ai_place`: only modes 1 and 4: `squads_create_for_new_map` X 0x8612EFE8 / M 0x14160FD50 creates squads whose
  `squads[].flags` (+32) bit 4 `initially placed` is set `[read]`; then clumps, flocks, cues, performances.
  `[tag]` **0 of 540** squads in m10 / m60 / m90 have it: campaign AI is all script-spawned.
- Spawners and dispensers are ordinary objects (dispenser = device); nothing is dispensed at load.
- A static preview shows placed scenery, crates, devices, vehicles, weapons, equipment, bipeds (incl.
  corpses), structure objects, skies; not AI, `not automatically` objects, ordnance drops or flocks.

## 12. Object draw distance, LOD and fade

*Helper-derived.* ε = 1e-4.

**No distance mesh LOD for objects.** `setup_geometry_state` (X 0x839D50B8 / M 0x1406584E0) →
`AssignMeshIndicesFromRegionPermutations` (X 0x831751D0) takes, per region, the permutation's `mesh index` and
`mesh count` only `[read]`.

**LOD distance** `[read]` `bounding_sphere_compute_lod_distance` X 0x82A66560 / M 0x140495580:
`d = max(0, |object sphere centre − camera| − radius) × S` (object +64, radius +76).

| S | Rule |
| --- | --- |
| both builds | `S = max(vertical_fov / 0.86 × (render height ÷ window height, integer), 0.001)`: `render_camera_build_projection` X 0x82B20C48 / M 0x1408ACBB0 stores 1/S at projection +0xC0, `c_player_view::compute_visibility` X 0x829D5248 / M 0x1408B57F0 inverts it. 0.86 rad = vertical FOV of 78° at 16:9; a scope lowers S. |
| **MCC only** | `c_visibility_collection::compute` M 0x140495660 (X 0x82B62A68 has no such code): for director camera modes 3, 0, 12, `S = min(1, (1.3613569 / user_fov) × S)`; user FOV from M 0x140168350 / 0x140168420 (default 78°, per-user override). Wider FOV → farther distances; S ≤ 1. |

**Distances are filled at tag load** `[read]`. R = `model.runtime bounding radius` (+592) = half the diagonal of
`render_model.compression info[0]` position bounds (six floats x0,x1,y0,y1,z0,z1 at +4), centre through `nodes[0]`
inverse matrix — `model_postprocess_bounding_sphere` X 0x82D97EE8 / M 0x1401DEFC0. Then `model_postprocess_lod`
X 0x82D92F60 / M 0x1401E0A80, for each value ≤ ε:

| `model` field | Default |
| --- | --- |
| `begin fade distance` +144, `disappear distance` +140 | only begin: disappear = 1.2·begin; only disappear: begin = 0.8·disappear; neither: disappear = max(100R, 25), begin = 0.8·disappear (R < ε: 2.0 / 2.5). Always disappear = max(disappear, begin, ε) |
| `shadow fade distance` +152 | begin; a set value is capped at begin |
| `imposter render distance` +156 | max(min(0.4·begin, 25R), 6) |
| `instance disappear distance` +168 | max(min(0.7·begin, 50R), 10) |
| `midrange` / `close detail disappear distance` +172 / +176 | 0.25 / 0.08 × imposter render distance, capped at it |
| `tessellation max draw distance` +180 | 3R |
| `imposter model` +64 | reference **cleared** unless the `impo` has a mesh with vertex and index buffer (mesh +24, +42 ≠ 0xFFFF) and its regions/permutations/mesh indices equal the render model's; if kept, `impo.brightness adjustment` (+8) = model +164 |

**Per frame** `[read]` `compute_lod_and_alpha` X 0x839D7378 / M 0x140657DB0.
`fade(d, D, pct, w, s)` (X 0x82A936C0 / M 0x140495D10): `D' = D·s`, `w' = min(D'·pct, w) + ε`; 1 below `D' − w'`,
0 from `D'`, linear between. `s` = current `performance_throttles` element: `object fade modifier` +20,
`object detail fade modifier` +24, `instance fade modifier` +16. `dd = d × clamp(3·dead, 1, 1.5)` (dead = ticks since
death / 255, bipeds/vehicles/giants).

| Case | model α | imposter α |
| --- | --- | --- |
| dd ≤ begin·s, has imposter | fade(dd, imposter render distance, 1, 2, s) | 1 − model |
| dd ≤ begin·s, none | 1 | 0 |
| beyond, has imposter | 0 | fade(dd, disappear, (disappear−begin)/disappear, disappear−begin, s) |
| beyond, none | that fade | 0 |
| cinematic LOD (`ObjectGetCinematicLOD` X 0x82AC3CC8 / M 0x140E311F0: object data flags 19 and 17) | 1 | 0 |
| `imposter policy` +162 = 1 never | takes the imposter's α when 0 | 0 |
| policy 2 always | 0 | 1 where model was > 0 |

Also: midrange / close detail = fade(dd, +172 / +176, 0.5, 1, s_detail) × model; instance α = min(model, fade(d, +168,
0.7, 4, s_instance)) when the render model has `instance placements`; shadow α (if `max shadow casting objects`
+56 > 0) fades over m = max(3, 1.25·shadow fade) ending at shadow fade + m. Bytes at render info +277 model,
+278 instance, +279 imposter, +280 shadow, +281/+282 detail; all zero → not drawn. Tessellation = 1 − clamp((d − 0.6T)/0.4T) `[read X]`
0x839D5638. Throttle element = players − 1 (co-op in one window: n + 2) of the scenario's tag, else globals
`[read X]` 0x829AE628; `[tag]` `globals\defaults\default`[0]: modifiers 1, 4 shadow casters.

**The fade is a 16-level stencil stipple, not alpha** `[read]`. `rasterizer_stipple_initialize` X 0x82A16180 /
M 0x140909420 fills stencil bits 0–3 (explicit 45 `stencil_stipple`, four passes) with
`p = (y>>1 & 1) | ((x^y)>>1 & 1)<<1 | (y & 1)<<2 | ((x^y) & 1)<<3` `[source]`. Per object
`setup_per_object_render_state` X 0x83B20EE8 / M 0x1408F7600 → `rasterizer_stipple_set_fade_byte(α, value, imposter)`
X 0x82A7D800 / M 0x140909740: ref = `(value & 0xF0) | (α >> 4)`, stencil mode 16 (GREATER_EQUAL, read mask 0x0F,
write 0xF0, REPLACE; M 0x140858420) — a pixel is kept iff `(α >> 4) ≥ p`. Imposters use mode 20 (LESS_EQUAL) with
α = 255 − imposter byte: the complementary pixels. Alpha blending exists only behind
`render_debug_enable_imposter_alpha_blend` (default 0).

**Object imposters** `[read]`: `c_imposter_renderer::render` M 0x1408A2900, stage 5 (pass 7), "object imposters":
explicit 116 `render_imposter`, vertex type 27, entry 0 (13 for shadow / z passes), stencil mode 9;
`s_render_type_imposter::render_object` M 0x1408F54E0 draws when the imposter byte ≠ 0. `[read X]` 0x82A7ED10 /
0x82A33008: per region, the `impo` mesh with the model permutation's mesh index, part 0; brightness constant
1 + `impo.brightness adjustment`.

`[tag]` 2,435 `.model`: all name an imposter, 1,672 resolve to a file (763 → no imposter); policy `never` 90;
disappear set in 178, begin fade in 144, **neither in 2,250**; imposter render distance set in 215.

**A previewer that always draws the model**: (1) draws objects the game has cut — by default gone at 100R,
stippled from 80R; (2) misses the `impo` mesh the game shows past ≈ 25R (min 6 wu) for 1,672 models; (3) misses
the stipple and the detail / instance / tessellation fades. Minimum: compute R and the
table, cut at `disappear·s`.

**Other culls** `render_object_should_be_visible` X 0x82AAAC40 / M 0x1408A9030 `[read]`: not drawn when the object
or a parent is hidden (`[read X]` 0x82B13520: header flags 0x20 / 0x400, object data flag 0).
`object_add_to_items` X 0x82AA2C30 `[read X]`: skipped when the placement's light-channel mask matches neither the
view's light nor shadow mask; optional PVS test.

## 13. Device machines and controls at rest

*Helper-derived.*

| Rule | Evidence |
| --- | --- |
| `device groups` (+456, 44 bytes): one runtime group per element, value = `initial value` (+32) | `create_initial_device_groups` X 0x84BA7800 `[read X]` |
| `device data` at +184: `power group`, `position group` (+186), `flags` (+188: 0 `initially open (1.0)`, 1 `initially off (0.0)`, 2 `can change only once`, 3 `position reversed`, 4 `not usable from any side`, 5 `closes without power`) | `device_place` X 0x84BA63B0 / M 0x140F2CCB0 `[read]` |
| power = scenario group value if `power group` set, else `flags.1 ? 0 : 1` | same; M 0x140F2CD34 |
| **position = scenario group value if `position group` set, else `flags.0 ? 1 : 0`** | same; M 0x140F2CDD2 |
| not from a scenario (`device_new`): power 1, position 0 | X 0x84BA4D20 / M 0x140F2CAA0 `[read]` |
| pose: channel 1 = the graph animation named **`position`** (id 261; else state `current:current:position`), channel 2 = **`power`** (262); frame set by playback ratio = position (**1 − position if `position reversed`**) and power; applied to the node orientations position first, then power | `device_setup_position_animation_channel` X 0x84BA9E58 / M 0x140F2DFF0; `DeviceInstance::Update` X 0x82A4B3F0 / M 0x140F2AAB0 (0x140F2AE7F–0x140F2AE98); `device_preprocess_node_orientations` X 0x82B44490 `[read]` |

So a door with no position group and no `initially open` shows frame 0 of `position`.

## 14. Kit data check

*Helper-derived (tags only, no IDA).*

All `[tag]` (`inspect --json` dumps, scripts `t1…t9.py` in `r2-h4/D/`); no IDA. **M60** =
`environments\solo\m60_rescue\m60_rescue` + 11 children (3 under `m60_design`); **GV** =
`levels\multi\ca_gore_valley\ca_gore_valley` + 9; **BON** = `levels\multi\ca_forge_bonanza` + 2. "Merged" = root, then
children pre-order (round 1 §10.5).

### 14.1 Placements per block after the merge

15 placement blocks in the definition. root / children (largest child) / merged; palette raw → de-duplicated by tag.

| Block | M60 | palette | GV | palette |
|---|---|---|---|---|
| scenery | 0 / 52 (`_3d` 27) / 52 | 13→13 | 20 / 458 (`_spawns` 313) / 478 | 42→29 |
| bipeds | 0 / 26 (`_3d` 12) / 26 | 6→2 | 0 | 0 |
| vehicles | 0 / 29 (`_3d` 18) / 29 | 21→14 | 13 / 7 (`_dom`) / 20 | 8→5 |
| equipment | 0 / 38 (`_3d` 19) / 38 | 13→6 | 0 | 0 |
| weapons | 0 / 47 (`_3d` 23) / 47 | 48→22 | 0 | 0 |
| machines | 0 / 5 (`_3d`) / 5 | 4→3 | 0 / 71 (`_dom` 41) / 71 | 8→8 |
| terminals | 0 / 2 (`_narrative`) / 2 | 2→2 | 0 | 0 |
| controls | 0 / 22 (`_narrative` 15) / 22 | 16→16 | 0 | 0 |
| dispensers | 0 | 0 | 0 / 13 (`_dom`) / 13 | 4→4 |
| sound scenery | 0 / 512 (`_audio`) / 512 | 29→29 | 0 / 252 (`_audio`) / 252 | 36→36 |
| effect scenery | 0 | 0 | 2 / 4 (`_dom`) / 6 | 2→2 |
| spawners | 0 / 9 (`_3d` 8) / 9 | 2→1 | 0 | 0 |
| crates | 7 / 282 (`_3d` 136) / 289 | 49→40 | 10 / 59 (`_dom` 35) / 69 | 19→14 |
| giants, creatures | 0 | 0, 3→3 | 0 | 0 |
| **all** | **7 / 1,024 / 1,031** | | **45 / 864 / 909** | |

- Null palette entries: 0. Dangling: both GV `effect scenery palette` tags (6 placements).
- `type` = −1 (no palette entry): M60 13 (5 scenery, 4 sound scenery, 2 machines, 1 vehicle, 1 crate); GV 0.
- `name` and `editor folder` are child-local: inside the own file's block in 759 / 759 and 1,390 / 1,390 uses;
  `object names[n]` (`object_type`, `scenario_datum_index`) points back at the placement in 750 / 759.
- GV: 583 of 618 scenery + crates + machines are `objects\multi\…` game-mode pieces (respawn_point 190…).

### 14.2 Placement datum, real values (M60 1,031 / GV 909 merged placements)

| Field | M60 | GV |
|---|---|---|
| `placement flags` | `create at rest` 298, `not automatically` 98, `attach physically` 20, `lock transform to env. object` 19, `store orientations` 17, `pvs bound` 14, `startup` 13, `lock name to env. object` 5, `attach with scale` 1; none 677 | `never placed` 5, `create at rest` 3; none 901 |
| `object id/origin bsp index` | ≥ 0: 306; −1: 725 | ≥ 0: 787; −1: 122 |
| `scale` | 0: 1,013; 1: 1; other 17 (0.1–2.5) | 0: 908; 0.652: 1 |
| `editor folder` / `name` set | 794 / 665 | 596 / 94 |
| `variant name` set; `active change colors` | 43 of 481; `secondary` 1 | 3 of 651; none |
| device `power group`, `position group`; `flags` | −1 on 29 of 29; `can change only once` 7, `initially off (0.0)` 6, `closes without power` 6, `initially open (1.0)` 2 | −1 on 84 of 84; none |
| `machine data/flags` | `ignores ai` 3 | `does not operate automatically` 41, `does not close automatically` 6 |
| `unit data` | `body vitality` 0 ×55; `dead` 18, `not enterable by player` 15, `opened` 14 | 0 ×20; no flags |
| `Pathfinding policy`; scenery `Lightmapping policy` | `Tag Default` except crates `STATIC` 7, `CUT-OUT` 4; `Tag Default` 52 of 52 | `Tag Default`; `Tag Default` 478 of 478 |

- `manual bsp flags`: set on 2 M60 vehicles. On all 1,940: `bsp policy` `default`, `can attach to bsp flags` 0,
  `parent id` (3 fields) and `light airprobe name` unset; weapons' `rounds left` / `rounds loaded` 0. `placement
  flags` has no difficulty bits. Only scenery placements have a lightmapping policy.
- `origin bsp index` is a root index stored in child files: the position is inside that sbsp's `world bounds`
  (+2 wu) in 300 / 306 and 787 / 787. M60 zone set 0 (BSPs 0, 1, 22) owns 55 placements by this field.
- GV `multiplayer data` (657 placements; M60: all defaults): `game engine symmetric placement` `ignore` and
  `game engine flags` 0 on all; `owner team` neutral 479, defender 94, attacker 42, third–eighth 42; `spawn flags`
  `hide unless megalo required` 401, `unique spawn` 34, `not initially placed` 0; `spawn order` 0: 482, 1–6: 175;
  `spawn time` 0: 630, 45–180: 27; `boundary shape` box 38, cylinder 19; `megalo label` 27 values (empty 230,
  `dominion` 127, `team_spawn` 48, `no_dom` 33, `ext_target` 30…); `megalo label 2` `extraction` 32, `ctf` 2.
- Of GV's 256 placements not hidden-unless-megalo, 229 are spawn / drop points and cameras; 27 are dressing
  (13 vehicles, 10 crates, 2 scenery, 2 effect scenery).

### 14.3 Multiplayer / Forge data

| | GV | BON (erosion, ravine, island alike) |
|---|---|---|
| `map variant palettes` / `entries` / `variants[].object` | 12 / 99 / 177 (0 dangling) | 17 / 125 / 411 (0 dangling) |
| by group | bloc 80, scen 27, weap 26, eqip 11, vehi 11, mach 11, dspn 10, bipd 1 | bloc 307, scen 29, weap 26, vehi 15, mach 12, eqip 11, dspn 10, bipd 1 |
| `sandbox budget`; `Drop sets` | 10000; 18 (`_ordnance`, points → scenery) | 30000; 10 (no points) |
| placements | §14.1 | root 23 scenery (19 spawn points, 3 cameras, 1 magnet); `_audio` 115 sound scenery; `_lightprobes` 11 `airprobes` |

- **A Forge canvas places no pieces**: the 307 `bloc` pieces exist only as palette variants. Canvases also
  have `map variant palettes compatibility` (1 `crcs`).
- Of BON's 407 palette tags, 170 render models have `forge lightmap atlases` (`rmla`: an `atlas geometry` copy with
  `lightmap texcoord`), 3 an `Lbsp`; 175 models have `Lightmap Flags` `generate forge atlas`. GV: 6 and 1.
- **No map variant file in the kit**: `~/Halo/halo4_mcc` searched for `*.mvar`, `*map_variant*`, `*.mapvariant`,
  `*variant*` folders → only `game_variant_settings` and 17 `GameEngineFirefightVariantTag`.

### 14.4 Other placed things

| | M60 | GV |
|---|---|---|
| `decorators[0].sets` / placements | 6 / 68,437, all `m60_art` (jungle_groundcover 44,614…) | 3 / **812**, `_decorators` (287, 254, 271); `decorator count` says 1,144 (stale; round 1 quoted it) |
| `decals` / `decal palette` | 0 / 41 (`m60_art`) | 13 / 2 (`_decals`: footprints, `scale x` 0.5, `scale y` 1) |
| `squads` / `squad groups` | 256 / 92; `flags` `braindead` 11, `blind` 10, `deaf` 7, `units not enterable by player` 5, `initially placed` 0 | 0 |
| `zone sets`, `skies`, `designer zones`, `flocks` | 29, 9, 25, 4 | 1, 1, 0, 0 |
| `trigger volumes`, `cutscene flags`, `cutscene camera points` | 441 (3 root), 66, 62 | 15, 0, 109 |
| `cinematics`, `puppetShows`, `thespian` | 4, 22, 0 | 0 |
| `device groups` | 0 | 6 (`_dom`; `initial value` 0, flags 0; unused by placements) |
| `object names`, `editor folders` | 674 (16 root), 128 | 316, 32 |

- Empty in both: `scenario attached effects` / `lens flares` / `light cones`, `neuticles`, `cubemaps`, `airprobes`.
- Decorator placement `bsp index` is two shorts (BSP, −1): valid in 37,929 of 68,437 (M60), and then the position is
  inside that sbsp's bounds in all 37,929; the other 45% hold −1 or garbage → assign by position.
- `zone sets[].required designer zones` (block flags, = `runtime designer zone flags`): non-zero in 28 of 29 M60
  sets. `designer zones[i]` = `name`, `references` (0–179 tag refs), a `palette index` block per object type:
  resource lists, not placements. Indices fit the merged palettes in 10 of 13 types (machines: 8 against 3).
- Streaming: `zone sets[].streaming_reference_tag` (29 of 29); `zone set switch trigger volumes` 44 (`m60_streaming`).

### 14.5 Lights, lightmap object data (M60 zone set 0; GV)

| | `00_peak` | `00_peak_a` | `00_peak_vista` | GV | GV `_vista` |
|---|---|---|---|---|---|
| `stli` definitions = instances | 149 | 141 | 47 | 339 | 0 |
| `light mode` | Static | Static | Static | Static 338, Dynamic 1 | – |
| `Light Type` Point / Spot / Directional | 36 / 113 / 0 | 50 / 91 / 0 | 0 / 45 / 2 | 104 / 235 / 0 | – |
| `Shadows` On; `Gobo Tag Path` set | 113; 25 | 91; 24 | 47; 0 | 234; 1 | – |
| `smet` `Light Cones` / `Effects markers` / `Airprobes` | 6 / 37 / 56 | 2 / 43 / 46 | 0 | 34 / 89 / 231 | 0 |
| sbsp `clusters` | 5 | 5 | 1 | 36 | 6 |
| `Lbsp` `instances` / `probes` / `airprobes` | 2,001 / 1,120 / 57 | 1,702 / 880 / 53 | 12 / 4 / 0 | 2,949 / 1,053 / 220 | 140 / 75 / 0 |

- `stli`: `sun`, `static analytic` Off on all 676; `indirect only` On 5 (GV); `runtime definition` null on all;
  kit (261 level `stli`, 37,858 instances): Static 36,197, Dynamic 1,492, Analytic 169; `sun` On 432.
- `smet` `Light Cones[i]` (120 B): `marker name`, `rotation`, `position`, `length`, `width`, `intensity`, `light
  color`, `light cone tag` (`licn`), `intensity curve`. `Effects markers[i]` (76 B): the first three and `optional
  attached effect` (`effe` or `lens`; sometimes null). `Objects`, `Object Palette` empty.
- sbsp, all five: `markers` 0 (GV 5 dummies); `marker light palette`, `(DEPRECATED) environment objects`, `cheap
  light references`, `runtime decals`, `preplaced decals`, `decorator sets`, `acoustics palette` empty.
- `Lbsp` non-empty top-level blocks: `clusters` (8 B), `instances` (36), `probes` (92), `airprobes` (80), `structure
  light instance data` (4; count = stli instances), bake bookkeeping, `imported geometry/*`. `probes[i]`: `vmf terms`[16] shorts, `analytical light index`, `sh terms`
  (`red` / `green` / `blue sh terms`[9] shorts, `analytical visibility`). `airprobes[i]`: `airprobe position`,
  `airprobe name`, `BSP index`, `analytical light index`, `sh terms`.
- `sLdT` has one block, `lightmap BSP references`. **Neither definition has a per-object probe block** (all
  blocks enumerated).
- `smet.Airprobes` are the unbaked twins of `Lbsp.airprobes`: Lbsp positions found in the smet 220 / 220,
  56 / 57, 45 / 53. Names are shared (GV: 30 names, 231 probes); `BSP index` is 0 everywhere.

### 14.6 Lightmapped objects

- Kit: 150 `render_model` set `lightmap bsp data reference` (147 files exist), 402 `forge lightmap atlases`.
- Placed tags whose render model has an `Lbsp`: M60 scenery 0 of 13, crates 4 of 37 (`unsc_bridge_a…d`, 5 of 288
  placements), machines 0 of 2, vehicles 3 of 9 (6 placements); GV scenery 0 of 25, crates 0 of 14, machines 0 of
  8, vehicles 1 of 5 (warthog ×6).
- Chain: `environments\shared\crates\unsc\unsc_bridge_b\unsc_bridge_b.crate` `object/model` → `.model` (`Lighting
  Info` = own `stli`, `Lightmap Flags` 0) → `render model` (`flags` 0, 8 meshes, `render geometry/
  per_instance_lightmap_texcoords` 8) → `Lbsp`: bitmaps per-pixel analytic, per-vertex
  565, lite 565 only; `instances` 8 (`lightprobe texture array index` 1, `analytical light index` 65535), `probes`
  0, `imported geometry/meshes` **0** (geometry and UVs stay in the render model); `Checksum from Structure BSP` =
  the render model's `runtime import info checksum`. Same shape in all 7 tags (instances = meshes).
- Crates and vehicles have no placement policy; all 38 placed scenery tags have tag `lightmapping policy`
  `Per-Vertex` (enum 0) and no `Lbsp`: the render-model reference is the only marker `[inferred]`.

### 14.7 Sky objects

- M60 `skies[]` 9 (`cloud *` unset, `active on bsps` 0); `default sky` → BSPs: 0 → 0, 22, 23; 1 → 7; 3 → 25;
  4 → 17; 5 → 4, 5; 6 → 1–3, 19, 20, 24; 8 → 8–11, 18, 26; −1 → 6, 12–16, 21; skies 2, 7 unused. GV: 1 → both.
- All 10 sky scenery: `.model` `flags` 0 (`If sky attaches to camera` unset), `Sky parallax percent` 0; render
  model 1 region, 1 permutation, 1 node, 1 `rigid` mesh, 4–20 parts = materials.
- `material shader`: M60 (98 slots) `srf_constant` 75, `srf_constant_vertalpha` 16, `srf_lambert` 4 (all
  `shaders\invalid`), `srf_constant_lightshafts` 2, `srf_env_distancefade_scroll_rgb_fresnel` 1; GV (11)
  `srf_constant` 5, `srf_ca_color_warp_vertmask` 2, `srf_ca_skybox` 2, `srf_ca_skybox_3tex` 1, `srf_blinn` 1.

### 14.8 Left to load or cache build (beyond round 1 §11)

| Field | Loose tags |
|---|---|
| `skies[].active on bsps` | 0 in 10 of 10 |
| placement `origin bsp index`; decorator `bsp index` | −1 in 70% (M60), 13% (GV); unset in 45% (M60) |
| `stli` instance `runtime definition` (`ligh`) | null in 676 of 676 |
| `variants[].resource dependencies`, `designer zones[].resource dependencies` | empty in all |
| `zone set audibility`, `lighting zone sets` | empty |

Stored, not left to load: `zone set pvs` (21 / 1) and the zone sets' `pvs index` and `runtime … flags`.

## 15. Open questions

| Area | Question | What was tried |
| --- | --- | --- |
| §2 | The surface-sample path in MCC in detail: how `c_geometry_sampler::sample` picks the triangle and lightmap UV, the CPU decode of the lightmap textures (`sample_lightprobe_textures`), the per-vertex variant, `SetVMFOrKeepOldVMF`. | Read on 360 only (X 0x8338D1C0, first ~40 %); the MCC function (0x1404F4660) does not decompile and only its call sequence was compared. Enough to state the rule, not to port it. |
| §2 | `RemoveHemisphereFromSHTerms` (M `sub_140417150`), the three candidate directions used to derive lobes from SH (M `sub_140416E20`), and the SH → 8-vector packing (M `sub_1408C2EB0`). | Bodies not read (the first does not decompile). The previewer's existing SH packing is assumed to be the same function's output. |
| §2 | Which objects carry multiplayer flag bit 0 (no lighting sample at all), and what string id 506 names in `light airprobe name`. | Seen only as a test (M 0x140FA4090, 0x140E5B4A0); the flag's setter and the string table were not followed. |
| §2 | The cinematic lighting override (`get_final_render_lighting`, `apply_cinematic_lighting`) and light rigs as a lighting source for objects. | Not read: cinematics are out of scope; light rigs are in §8. |
| §2 | Whether a previewer may skip the ray cast and use air probes alone. | By §2.6 the two differ in kind (probe-only: SH only; surface: lobes + SH × c). No data was taken on how different the pictures are; the kit shows probe-first flags on a minority of object tags (§2.3). |
| §2.8 | The Forge light baker's maths and when its atlas is ready. | Only the arming rule (360) and `SetupForgeLitObject` (MCC) were read. |
| §3 | Object-shadow generate / apply bodies in MCC: the variance blur, the stencil volume, the mask write masks, and how shadow type 1 (machines) draws. | Read on 360 only (X 0x83A99FA0, 0x83A9ACE8). In MCC `render` and `render_third_person_shadows` were read (selection rules confirmed) and the per-mode apply-shader table was found identical (M 0x141B71328); `render_shadow_apply` (M 0x140895B10), `render_first_person_shadow` and `render_ambient_apply` were not read. |
| §3 | Is the per-object sun occlusion query ever resolved in MCC? | `BatchOcclusionQuery` is called (M 0x1408BB070); round 1 found `GenerateOcclusionQuery` absent from the frame. `RetrieveAndReset`'s MCC twin was not located. |
| §4 | Stencil state while the sky draws, and whether `sub_1408F4B10(0, 1)` (called between objects and sky in the albedo stage) changes any state. | `submit_and_render_sky` and `setup_states_for_pass` read; `sub_1408F4B10` does not decompile and was not disassembled. |
| §5 | Default bitmap of a `reflection_map` parameter left empty (113 materials). | Not looked up in the `material_shader` parameter defaults. |
| §1/11/13 | Where is spawn flag `not initially placed` (bit 1 → object flag 8) consumed? | not in `create_all_objects`, `build_object_placement_data`, `object_placement_allowed_by_game_engine`, `c_candy_spawner::initialize`, `game_engine_register_object` (X) |
| §1/11/13 | Geometric BSP test for "always placed" types | `calculate_object_creation_bsp_attachment` located, body not read |
| §1/11/13 | How change colours / variant are applied | `object_new` (M will not decompile) read only around parenting and MP |
| §1/11/13 | Names' `object_type` / `scenario_datum_index` after the merge | merge fixup of these custom block-index fields not checked |
| §1/11/13 | `unit_place`, `scenery_new`, pruning globals, zone-switch survival in MCC | 360 only |
| §1/11/13 | Exact child transform at a parent marker; marker absent | `object_attach_to_marker_immediate` read in outline; `object_get_markers_by_string_id`, `object_align_marker_to_matrix` not read |
| §6–7 | Is load-context flag bit 0 set on a normal load (indices reset)? | Postprocess read in both builds; flag not traced. |
| §6–7 | Where is decs `decal scale override` (+16) read? | Not in the MCC input, proto or build functions. |
| §6–7 | What sets gate `sub_1408A9A50` (pointer `off_142498BC0[1]`); mapping of old `decal_system` layouts at load; `sub_14079FA10`; stencil modes 9 / 10 / 29; z-mode 6 bias; MCC `c_geometry_sampler::sample` (Hex-Rays fails) | Not read. |
| §8/10 | Does the smet merge run before or after the child-scenario merge? | call site M 0x14012B340 read in asm only |
| §8/10 | Readers of `stli` `screen space light shader override` / `Sun Intensity Multiplier`; other readers of `sbsp.markers` | none in the paths read; no image-wide search |
| §8/10 | MCC twins of the `[read X]` rows (effect scenery, neuticles, performances, cloth wind) | not located |
| §3.4/9/12 | How shaders use the detail bytes and instance α | Only their computation was read |
| §3.4/9/12 | Placement culls (object flags, light channels), PVS, inactive BSPs in MCC | 360 `object_add_to_items` only |
| §3.4/9/12 | Imposter draw constants and vertex layout in MCC | 360 only; MCC shader / pass / stencil confirmed |
| §3.4/9/12 | What the 0xF0 stencil nibble (`value`) carries | Not followed |
| §3.4/9/12 | Which cameras MCC's FOV rule covers | Modes 3, 0, 12 not named |
| §14 | Which placements exist per zone set when `origin bsp index` is −1 | data only |
| §14 | Is `hide unless megalo required` honoured without a game variant (GV 401) | tabulated only |
| §14 | `m60_streaming` `zone set switch trigger volumes` index volumes 378–431; the file has 64 | merged range 377–440: derived, stale? |

## Appendix: MCC functions named this round

Named in `halo4_tag_test.exe.i64` (`::` written `__`), database saved. Names
are the 360 symbol of the twin function. Functions read but left unnamed are
quoted by address in the text.

**Object lighting, shadows, sky (§§2–4).** 0x1408A87D0 object_update_cached_render_lighting · 0x1408A7D10 object_refresh_lighting · 0x1408A77F0 object_get_cached_render_state · 0x1408A6C20 interpolate_lightmap_sample · 0x140FA4090 lights_prepare_for_object_static_new · 0x140FA3370 lights_airprobe_lighting_at_point_new · 0x140FA34A0 lights_distant_lighting_at_point_new · 0x1404F4660 c_geometry_sampler__sample · 0x1404F5820 …__sample_air_probes · 0x1404F69F0 …__sample_one_air_probe · 0x1404F1B40 s_geometry_sample__SetAnalyticLightInfo · 0x1404EFA40 …__CalculateConfidence · 0x1404EFA90 …__Clear · 0x1408E6FE0 s_lightmap_sample__clear · 0x1408E6D50 …__calculate_shadow_direction · 0x1408C3F30 c_lighting_interface__setup_object_lighting_for_pass · 0x1408C2550 …__GetAnalyticLightData · 0x1408C28F0 GetBlendedProbe · 0x1408F5340 s_render_type_default_opaque__render_object · 0x1408F5DF0 …__render_object_mesh_parts · 0x1408F5BB0 c_object_renderer__render_object_mesh_part · 0x1408F7600 …__setup_per_object_render_state · 0x1408F47C0 …__adjust_sky_object_position · 0x14086BC70 ForgeLightBaker__SetupForgeLitObject · 0x140894F80 c_lightmap_shadows_view__render · 0x140896E40 …__render_third_person_shadows · 0x1408950C0 …__render_first_person_shadow · 0x1408A6370 RenderObjectGetShadowType · 0x1408A64A0 RenderObjectGetShadowTypeFromObjectDefinition · 0x1408BB070 c_sun_visibility__BatchOcclusionQuery · 0x14088C220 c_structure_renderer__lightmaps_available_on_any_active_bsp · 0x140846B00 rasterizer_force_default_lighting · 0x1408A95B0 c_dynamic_cubemap_sample__search_for_cubemap_sample. Read, unnamed: 0x140E5B4A0 (resolves `light airprobe name`), 0x14039B8A0 (render model has a valid own lightmap), 0x1408F3870 (visible-object loop for a pass).

**Placement, map variant, devices, AI (§1, §11, §13).** Every `M` function address given above with a 360 name now carries that name (`::` → `__`). Also named: 0x140E2A470 object_placement_data_new_from_scenario_object_by_palette · 0x140E29B50 object_placement_data_new · 0x140E2C6B0 scenario_object_get · 0x140E2C7E0 scenario_object_get_palette_entry · 0x140E2C790 scenario_object_get_object_definition_tag_index · 0x140E2C620 scenario_get_object_type_scenario_datums · 0x140E4A820 object_new_from_scenario · 0x140E48050 object_new · 0x140EC9D50 object_type_place · 0x140EC8DF0 object_type_definition_get · 0x140F2C480 device_group_new · 0x140F2C3B0 device_group_get_from_scenario_index · 0x140F2E130 device_setup_power_and_overlay_track_animation_channel · 0x140567000 c_animation_channel__set_frame_position_from_playback_ratio · 0x1402EA090 c_map_variant__copy_placement_data_to_variant_properties · 0x1402E9480 c_map_variant__build_object_placement_data · 0x14013BF70 game_create_missing_objects · 0x140F25FE0 s_multiplayer_object_properties__initialize_from_object_definition_and_scenario_placement · 0x14051EFA0 game_engine_is_sandbox · 0x14013D880 game_is_multiplayer.

**Decorators and decals (§6–7).** Addresses: `0x14` + digits. 01572A0 structure_bsp_build_decorators_from_scenario · 015A0E0 structure_bsp_connect_to_scenario_resources_locked · 0155830 compress_placement · 0450690 s_decorator_placement__adjust · 0450370 scenario_decorator_block_postprocess · 04FC840 compress_real_vector3d_to_UHenDN3 · 04FD430 uncompress_UHenDN3_to_real_vector3d · 08847D0 s_decorator_lightmap_sampler__initialize_for_new_structure_bsp · 0885A70 structure_bsp_light_decorators_from_scenario · 0884890 light_placement · 088C200 c_structure_renderer__lightmaps_available · 08F9E20 c_decorator_lod_renderer__render · 0884790 s_decorator_set__get_decorator_explicit_shader · 08F99F0 c_blur__setup_decorator_constants · 0849A30 rasterizer_camera_get_fov_pixel_linear_scale · 0887BB0 c_performance_throttles__get_current_performance_throttles · DecalManager__: 025D6D0 InitializeForNewStructureBSP, 025C250 CreateFromScenario, 025F280 ScenarioDecalToDecalInput, 025C040 CreateFromMessage, 025DB30 ProcessProtoDecal, 0259FD0 BuildDecalGeometry, 0259960 BuildCheapQuadGeometry, 025B860 CollectHavokTriangles, 025B040 CollectBSPTriangles, 025A790 ClipAndSubmitMesh, 025FEE0 SubmitPolygonFan, 025F3C0 SetupTriangle, 025D160 GenerateUVCoords, 025D8F0 IsObjectOKToDecal, 025E2A0 ReInstanceStaticDecals, 025FA10 SimThreadAddNewDecal, 025CBC0 FindOrAllocateDecalSystem · DecalSystem__: 025E860 Render, 025F1B0 RenderPrimitives · c_rasterizer_states__: 08586D0 set_z_buffer_mode, 0857BA0 set_cull_mode, 0857B70 set_color_write_enable, 0857E90 set_stencil_mode, 08576D0 set_alpha_blend_mode, 0857D70 set_separate_alpha_blend_mode.

**Lights and effects (§8, §10).** 0x140E62590 lights_initialize_for_new_structure_bsp · 0x140E61790 lighting_info_light_place_instance · 0x140E61C80 lights_add_structure_bsp_marker_lights · 0x140E5F960 light_new_unattached · 0x140E612B0 light_update_from_lighting_info · 0x14009FF00 global_structure_lighting_info_get · 0x140EB3400 light_definition_get · 0x140E5EE10 light_color_too_dark · 0x140E607A0 light_submit_lens_flares · MidnightLightParfait__: 0x1408DDA00 Render, 0x1408DE150 RenderIndex, 0x1408DB880 BuildLightDrawList, 0x1408DAE80 AddDatumLightToDrawList, 0x1408DD5A0 MidnightLightFromDefinition, 0x1408DE5C0 RenderSSLightInternal, 0x1408DEFC0 RenderSpotlight, 0x1408DFB40 RenderSpotlightInternal, 0x1408DDC90 RenderDirectionalLightInternal, 0x1408DED10 RenderShadow, 0x1408DE4E0 RenderLightShadow, 0x1408DBD80 CollectShadowOccluders, 0x1408DD2F0 MidnightLightBuildRenderGeometry, 0x1408E0210 SetupDeferredSamplers, 0x1408DBD50 ClearMidnightLightDrawList · c_lights_view__: 0x1408AFFB0 build_simple_light_draw_list, 0x1408AFCC0 add_structure_marker_cheap_screenspace_lights_to_draw_list, 0x1408B0000 clear_simple_light_draw_list, 0x1408B01F0 submit_simple_light_draw_list_to_shader, 0x1408B01B0 submit_light_draw_list_to_shader, 0x1408B0090 set_simple_light_count, 0x1408B0100 submit_attachments · light_shadow_parameters__: 0x140EB33D0 get_surface_from_quality, 0x140EB3390 get_resoultion_from_quality · 0x14088D640 c_structure_renderer__render_lights · 0x1408498C0 c_world_view__CalculateDistanceThrottles · LightConeInstance__: 0x1403AE540 SubmitAll, 0x1403AE0F0 RenderCallback · 0x1408CF160 LensFlaresCreateScenarioAttachedLensFlares · 0x14036B3C0 EffectsSpawnScenarioEffects · 0x140378C10 effects_render · 0x140378340 effects_initialize_for_new_structure_bsp · 0x140378DD0 effects_update · 0x140162460 StructureMetaDataMerger__CopyMarkers · 0x1414F8A60 flocks_initialize_for_new_structure_bsp · 0x1414F6A00 flock_place. (0x1401622B0 StructureMetadata__CopyDataToScenario: named already.)

**LOD, cluster data, SSAO / clouds (§3.4, §9, §12).** 0x14015A540 structure_bsp_connect_to_scenario_resources_unlocked; 0x1403D22F0 scenario_cluster_data_is_dirty; 0x14012DD70 update_structure_bsp_slave_block; 0x1400A33A0 scenario_modify_zone_activation_internal; 0x1401161A0 scenario_postprocess; 0x14009FAB0 global_structure_bsp_tag_source_get; 0x14009F8F0 global_structure_bsp_tag_reference_get; 0x140657DB0 compute_lod_and_alpha; 0x140658D20 visibility_render_objects_setup_render_info; 0x1406584E0 setup_geometry_state; 0x140495D10 c_visibility_collection__compute_alpha_fade_from_distance; 0x140495580 …bounding_sphere_compute_lod_distance; 0x140495660 …compute; 0x1408B2900 render_visibility_camera_collection_compute; 0x1408B57F0 c_player_view__compute_visibility; 0x1408ACBB0 render_camera_build_projection; 0x140E311F0 ObjectGetCinematicLOD; 0x1408A9030 render_object_should_be_visible; 0x1401DE690 model_postprocess; 0x1401E0A80 model_postprocess_lod; 0x1401DEFC0 model_postprocess_bounding_sphere; 0x140909420 rasterizer_stipple_initialize; 0x140909740 rasterizer_stipple_set_fade_byte; 0x1409096F0 rasterizer_stipple_deactivate_fade; 0x140858420 c_rasterizer_states__set_stencil_mode_with_value; 0x1408A35C0 c_imposter_renderer__setup_shader; 0x1408F54E0 s_render_type_imposter__render_object; 0x1408A9CF0 c_rasterizer_globals__get_explicit_shader; 0x1408AA680 c_rasterizer_shaders__set_explicit_shaders_with_globals; 0x1408990D0 render_method_submit_set_gel_texture; 0x140895B10 c_lightmap_shadows_view__render_shadow_apply

