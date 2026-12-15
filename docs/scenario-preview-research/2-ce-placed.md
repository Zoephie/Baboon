# Halo CE (MCC build): what stands in a level and how it is created, lit and drawn

Round 2 research for the scenario previewer. Builds on `1-ce-level.md` (frame order, structure passes, sky, fog). Scope: placed objects, object lighting in a BSP, object shadows, detail objects, decals, level lights and lens flares, ambient things, AI at load, LOD, devices at rest. Fog screen, water, glass and weather are a later round.

## 0. Method, sources, conventions

| Tag | Meaning |
|---|---|
| `[read]` | Decompiled this round. `MCC` = `haloce_mcc_tag_test.exe` (the target), `HCEX` = `HCEX_Release.xex` (Xbox 360 Anniversary; Bungie names and struct types), `SAP` = `haloce_mcc_sapien.exe`. |
| `[tag]` | Seen in a kit tag under `~/Halo/haloce_mcc/tags`. |
| `[src]` | Read in the kit shader source `~/Halo/haloce_mcc/shaders`. |
| `[inferred]` | Not read directly; reasoning given. |

- Tag offsets are decimal byte offsets from `definitions/haloce_mcc/<group>.json`. HCEX object-datum offsets differ from MCC's (HCEX has a 4-byte longer header and extra network fields); the tag offsets are the same in both.
- 78 more MCC functions were named in the database and saved. All carry the HCEX name of the function they match by structure, constants and asserts, except six descriptive names of mine with no HCEX counterpart read: `scenario_postprocess` 0x872E60, `scenario_merge_child_scenarios` 0x8733D0, `rasterizer_dx9_set_model_lighting` 0x8403E0, `structure_decals_recreate_for_pvs` 0x894790, `structure_decals_create_for_cluster` 0x8946A0, `game_engine_mcc_map_fixups` 0x553C30.
- Kit surveys reuse round 1's classic-tag reader (`scratchpad/r2-ce/ctag.py`, `survey*.py`): 59 `scenario`, 96 `scenario_structure_bsp`, 469 `gbxmodel`, all object tags.
- **Byte order in loose tags** `[tag]`: typed fields are big-endian; fields the definition declares as `pad`/`skip` but the tools fill at run time are **little-endian** leftovers: sbsp `runtime decals` elements, cluster pad at +12 (first runtime decal index, count), `object names` pad at +32 (object type, placement index). Round 1 found the same for structure vertices.
- Render-state ids are D3D9 numbers as in round 1.

## 1. Placement → object creation

### 1.1 Where it happens in level load

`game_initialize_for_new_map` `[read]` MCC 0x54CDF0, HCEX 0x83687B78. After every subsystem's `*_initialize_for_new_map` (… `devices`, `game_engine`, `ai`, `hs`, `recorded_animations`, `cheats`), in this order:

1. `objects_place()` — MCC 0x809520, HCEX 0x836EE188: sets `object_globals->initial_placement = 1`, calls `object_types_place_all(global_scenario)`, clears the flag.
2. MCC only: `game_engine_mcc_map_fixups()` 0x553C30 (1.7).
3. `if (!game_in_editor()) ai_place()` — MCC 0x4B1430, HCEX 0x836E7700 (8).

Before that, at scenario load, the MCC tag build runs `scenario_postprocess` `[read]` MCC 0x872E60: merges child scenarios (1.8), fills `object names[i]` pad +32/+34 with the object type and placement index of the placement that uses the name (MCC 0x7FD1B0), and rebuilds `bsp switch trigger volumes` from trigger volume names of the form `bsp<source>,<destination>` (MCC 0x873880; a cutscene flag named `safe…` inside the volume is recorded). The last corrects round 1's reading that only d40 has switch entries: they are derived at load.

### 1.2 The walk: `object_types_place_all`

`[read]` MCC 0x7FE5D0 (with `object_types_place_objects` inlined), HCEX 0x83702EC0 + 0x83702C10. Returns at once in the editor (`game_in_editor()`).

Object type table `[read]` MCC 0xC50FDC, HCEX `object_type_definitions` (identical offsets and sizes in both):

| # | Type | Placement block (offset, element size) | Palette (offset) | `datum_place` MCC / HCEX |
|---|---|---|---|---|
| 0 | biped | `bipeds` 552, 120 | 564 | 0x8C3B30 / `biped_place` 0x837AC378 |
| 1 | vehicle | `vehicles` 576, 120 | 588 | 0x8E4120 / 0x8375CCF8 |
| 2 | weapon | `weapons` 624, 92 | 636 | 0x8F4490 / 0x836D84D0 |
| 3 | equipment | `equipment` 600, 40 | 612 | 0x8E72F0 / 0x837B5DC8 |
| 4, 5 | garbage, projectile | none | | |
| 6 | scenery | `scenery` 528, 72 | 540 | 0x80A810 / 0x837E9D58 |
| 7 | machine | `machines` 660, 64 | 672 | 0x51C1C0 / 0x837BBE60 |
| 8 | control | `controls` 684, 64 | 696 | 0x51BC60 / 0x837E9A78 |
| 9 | light fixture | `light fixtures` 708, 88 | 720 | 0x51C050 / 0x837E99B0 |
| 10 | placeholder | none | | |
| 11 | sound scenery | `sound scenery` 732, 40 | 744 | none |

Palette elements are 48 bytes: tag reference at +0 (tag index at +12).

Order of creation:

1. Multiplayer vehicle selection is prepared (1.7).
2. Types 0..11 **except 6 and 9**, in type order, each block in element order: bipeds, vehicles, weapons, equipment, machines, controls, sound scenery. Vehicles are skipped entirely on a network client (`game_connection() == 1`) and in the race game engine. Each element goes through `object_new_from_scenario`; `objects_garbage_collection` runs after each.
3. Scenery (6) and light fixtures (9), **for the current BSP only** (`object_types_place_objects(place = true)`):
   - Once per BSP (bit in `processed_bsp_flags`): for every placement with a valid palette index, bit `bsp_index` of the word at placement +32 (a pad in the tag, zero on disk `[tag]`) is set when the placement position, or failing that the palette object's `bounding offset` (object +8) transformed by the placement rotation and position, lies in a BSP leaf (`scenario_leaf_index_from_point != −1`); else cleared.
   - Then each placement is created if: it has no name or its name has no object yet, **and** `not placed` bit 0 is clear, **and** its bit for the current BSP is set.
   - `object_types_reconnect_to_structure_bsp` (HCEX 0x83703218) calls the same function after a BSP switch, so scenery and light fixtures follow the loaded BSP. All other types are created once, whichever BSP they stand in.

A previewer showing one BSP should therefore show: every non-scenery placement (objects outside the BSP exist but are "outside of map"), and scenery/light fixtures only where the position (or bounding-offset point) is inside that BSP `[inferred from the rule above]`.

### 1.3 The placement datum

Common head, 40 bytes (`scenario_object_datum` `[read]` HCEX type; `[tag]` definitions):

| Off | Field | Use at load |
|---|---|---|
| 0 | `type` (short, palette index) | −1 → nothing created |
| 2 | `name` (short, `object names` index) | −1 = unnamed. If the name already has an object, the placement is skipped. Otherwise `object_name_list[name] = object`, object `name_index` set. Max names: 640 MCC (0x280), 512 HCEX |
| 4 | `not placed` (word flags) | **Only bit 0 (`automatically`) is tested** (1.6) |
| 6 | `desired permutation` (short) | Copied to `object_placement_data.variant_number` → object `variant_number` (1.4) |
| 8 | `position` | Object position |
| 20 | `rotation` (euler 3) | `vectors3d_from_euler_angles3d(&forward, &up, rotation)` |
| 32 | pad (word): on-BSP bits | Run-time, scenery and light fixtures only |
| 34 | equipment only: `misc flags` | 1.5 |
| 36 | `appearance player index` (MCC) | Not read by the functions below |

Per-type tails:

| Type | Offsets | Fields |
|---|---|---|
| scenery, biped, vehicle, weapon | 40..71 | Pad in the tag ("change colors", "regions", 2 longs). HCEX `scenario_object_permutation`. **MCC ignores it**: `object_add_scenario_permutation` is an empty stub (MCC `nullsub_1081`, reached from 0x80A810, 0x8E4120) `[read]`. HCEX has a body, not read |
| biped, vehicle | 72 `body vitality`, 76 `flags` {dead} | `unit_place` |
| vehicle | 88 `multiplayer team index` (byte), 90 `multiplayer spawn flags` (word) | 1.7 |
| weapon | 72 `rounds left`, 74 `rounds loaded`, 76 `flags` {initially at rest, obsolete, does accelerate} | `weapon_place` |
| machine, control, light fixture | 40 `power group`, 42 `position group` (shorts, `device groups` index), 44 `flags` {initially open (1.0), initially off (0.0), can change only once, position reversed, not usable from any side} | `device_add_scenario_information` (10) |
| machine | 48 `flags` {does not operate automatically, one-sided, never appears locked, opened by melee attack} | Copied bit for bit to the machine datum flags |
| control | 48 `flags` {usable from both sides}, 52 short "DON'T TOUCH THIS" | Bit 0 → control flag 1; bit 4 → control flag 2; +52 minus 1 = HUD override string index |
| light fixture | 48 `color`, 60 `intensity`, 64 `falloff angle`, 68 `cutoff angle` | Copied to the datum (6.1) |

### 1.4 `object_new_from_scenario` and `object_new`

`[read]` MCC 0x804AE0, HCEX 0x836F2248. Returns −1 (nothing created) when: palette index −1; `initial_placement` and `not placed` bit 0 set; the name already has an object; the palette entry has no tag.

Otherwise: `object_placement_data_new` (definition, owner none, four change colours = white), position, forward/up from the rotation, `variant_number = desired permutation`, `object_new`, then `object_type_place(object, datum)` (each part's `datum_place`: object → unit/item/device → final type), then the name. MCC passes a network role argument (irrelevant here).

`object_new` `[read]` MCC 0x804D80, HCEX `object_new_with_datum_role_control` 0x836F16C8. What matters for a still picture:

| Step | Rule |
|---|---|
| Definition remap | With a game engine running, `game_engine_remap_object_definition` may swap the tag (multiplayer weapon/vehicle sets) |
| `datum_adjust_placement` | Bipeds only (`biped_adjust_placement` HCEX 0x837AC3C0): biped `flags` (+756) bit 3 `physics pill centered at origin` set and bit 2 `flying` clear → position += up × `collision radius` (+1068) |
| Position | position += up × `object_placement_data.height` (0 from the scenario) |
| Shadow flag | object tag `flags` (+2) bit 0 `does not cast shadow` → object flag 0x40000. Type `new` procs add more (3.1). **MCC only**: after the type procs, if 0x40000 is set, tag bit 0 is clear and tag bit 5 `cast shadow by default` is set → 0x40000 cleared |
| Per-type flags | `scenery_new`, `sound_scenery_new`, `device_new`: 0x40000. `machine_new`: 0x2000, plus 0x4000 and 0x8000 when machine `flags` (+658) bit 2 `elevator`. `unit_new`, `item_new`: 0x6000. Scenery with an animation graph starts a random animation permutation (flag 0x80) |
| Region permutations | `object_choose_random_region_permutations` MCC 0x8068A0: per region, candidates = permutations whose name ends in `-<variant>`; if none and a variant was asked, candidates with no number; one candidate → it; several → `random_range` on the **global** random seed. In MCC `object_new` wraps this: variant > 0 → choose by it; if that fails, or variant ≤ 0, choose with −1, then take the first region's chosen permutation number (permutation +36, run-time) as the variant and choose again so regions match (`head-7` with `body-7`) |
| Colours | `object_choose_random_change_colors(object, placement colours)` |
| Then | vitality, node matrices, connect to map, function values, change colours, `widgets_new`, `attachments_new` |
| Creation effect | object `creation effect` (+160) → `effect_new_from_object` |

### 1.5 Per-type `place`

| Proc | Rule `[read]` both builds unless noted |
|---|---|
| `unit_place` MCC 0x8D7E90, HCEX 0x836D2760 | `body vitality > 0` → object body vitality = that value (not clamped; kit has 3.0 on three bipeds `[tag]`). `flags` bit 0 `dead`: a ping animation is started; if the unit ends in animation state 25, its weapons are deleted, vitality and shield set to 0, death time = now, object flag 0x20000 set, and the animation frame is set to `frame_count − 4` (min 0) of the current animation: a corpse in the last frames of a death animation (HCEX read; MCC not compared line by line) |
| `weapon_place` | If the weapon has magazines: unloaded rounds = min(`rounds left`, magazine 0 `rounds total maximum` @+8), loaded = min(`rounds loaded`, magazine 0 @+10). Bit 0 `initially at rest` → object flag 0x20 (does not fall); else position z += 0.05. Object flag 0x20000 set. Bit 2 `does accelerate` clear → item flag 0x20 |
| `equipment_place` | Same at-rest / accelerate rules from `misc flags` (+34). Object flags 0x60000 set: **placed equipment never casts a shadow** |
| `scenery_place` | HCEX: scenario permutation only; MCC: nothing |
| `machine_place`, `control_place`, `light_fixture_place` | 10, 6.1 |
| sound scenery | No place proc; object only (7) |

### 1.6 What is not created at load

- `not placed` bit 0 (`automatically`): skipped at load; scripts create it later with `object_create` (`object_new_by_name` MCC 0x804A60, HCEX 0x836F2CA8, which clears `initial_placement` so the flag is ignored).
- **Bits 1–3 (`on easy/normal/hard`) and bit 4 (`use player appearance`) are not tested** in `object_types_place_all`, `object_types_place_objects` or `object_new_from_scenario` in either build `[read]`. No caller of `game_difficulty_level_get` in HCEX is a placement function (callers listed: encounter creation, allegiance, achievements, save film, game state) `[read: xrefs]`. Whether another path applies them was not found (open question 1). The kit uses them `[tag]`: difficulty bits (values 2, 3, 4, 6, 7, 8, 12) on 215 placements, mostly scenery (96), vehicles (43), equipment (41) and machines (26); bit 4 (values 16, 17) on 14.
- Named placements whose name already has an object.
- Scenery/light fixtures outside the current BSP.
- Vehicles in multiplayer per 1.7.
- Sapien ignores all of this: `[read]` SAP 0x4DC800 (called from `editor_renderer.cpp` 0x432E70, 0x432FE0) creates or updates one object per placement element with a valid palette entry, with no test of the datum's flags; placeholders and sound scenery get a type-10 placeholder object for display.

### 1.7 Multiplayer maps

**Vehicles** — `vehicle_remapper_*` `[read]` HCEX 0x83700DC8 (init), 0x83700EE8 (add), 0x837013D8 (process), 0x83701470 (should spawn); MCC 0x7FF070, 0x7FEDF0, 0x7FF490 (no teams), inline in 0x7FE5D0 (teams), 0x7FF250 (default test).

- No game engine (campaign): every vehicle placement is created (subject to 1.6).
- Race engine (index 5): no scenario vehicle is created.
- Otherwise only vehicles whose tag is one of the six in `globals.multiplayer information[0].vehicles` are considered; any other vehicle tag is not created.
- A placement is eligible when its `multiplayer spawn flags` allow the engine: CTF (1) bit 9, slayer (2) bit 8, oddball (3) bit 11, king (4) bit 10. Team = `multiplayer team index` (≥ 2 → 0).
- If the variant's vehicle set for that team is "default" (low 4 bits of the variant's per-team vehicle word = 0): create the eligible placements that have the **default** bit for the engine: slayer bit 0, CTF bit 1, king bit 2, oddball bit 3.
- Custom set: per vehicle type and team the variant gives a count; the first N eligible placements are created.
- Kit `[tag]` (multiplayer scenarios): flags 0xF00 (allowed everywhere, default nowhere) 78, 0xF0F 51, 0x200 30, 0xD00 22, 0xD0D 12; team index 0 or 1.

**Netgame equipment** — `game_engine_update_item_spawn` `[read]` HCEX 0x8374CE38, MCC 0x55EFE0 (client side `netgame_equipment_new_from_network` MCC 0x562710). Run every tick by `game_engine_update`, not at placement:

- Entry (144 bytes): `flags` {levitate} @0, four game types @4, `team index` @12, `spawn time` @14, run-time object index @16 (pad), `position` @64, `facing` @76, `item collection` @80.
- `match_game_type(engine, 4, types)` (MCC 0x561EE0): true if any type equals the engine, or is 12 `all games`, or 13 `all except ctf` and engine ≠ CTF, or 14 `all except race and ctf`. With no engine: true only if all four are 0.
- Period in ticks = `spawn time` × 30, else `item_collection.spawn time` (+12) × 30, else 900; plus a stagger `int(index / count × 300)`. An entry fires when `game_time % (stagger + period) == 0`, so **every matching entry spawns at tick 0**.
- Item = `random_item(item collection)`; forward = `vector3d_from_angle(facing)`; `levitate` → object flag 0x20. A collection with exactly one permutation is tracked for respawn.
- Kit `[tag]`: 1089 entries; types (12,0,0,0) 852, (1,…) 74, (13,…) 66, (1,2,3,4) 45; `levitate` on 8.

**Netgame flags** (148 bytes: position, facing, `type` {ctf - flag, unused, oddball - ball spawn, race - track, race - vehicle, unused, teleport from, teleport to, hill - flag}, `usage id`): positions for the game engines. Consumers by xref only `[read: xrefs]` HCEX: `find_netgame_flag` ← `ctf_engine_initialize_for_new_map` 0x83806098 (creates the flag weapon), `oddball_engine_initialize_for_new_map` 0x83816FE0, `race_engine_player_update`; `find_netgame_flags` ← `find_hill`, `game_engine_update_teleporter`. Teleporters have no object of their own; the visible base is ordinary scenery. Nothing stands on the map from a netgame flag without a game engine.

**Starting equipment** (204 bytes) and **player starting profile**: read only when a player spawns (MCC 0x560AA0 is the only reader of scenario +912). No object at rest.

**MCC map fix-ups** `[read]` MCC 0x553C30, only with a game engine running, keyed on an MCC map id: for one map a helper (MCC 0x556E30, not read) is called twice with `item collections\single weapons\sniper rifle` and hard-coded positions near (9.07, 4.5, 5.59) and (−9.03, −4.33, …), adding or moving netgame equipment; another has a `teleport to` netgame flag and the scenery `scenery\teleporter_base\teleporter_base` moved to (−1.47, −0.417, 2.795). The map ids were not resolved to names.

### 1.8 Child scenarios

- Kit `[tag]`: 10 of 59 scenarios have child scenarios, all campaign: a10 (x10, x20, x30, a10_scavenger), a30 (a30_scavenger), a50 (a50_cinema, a50_scavenger), b30 (b30_scavenger), b40, c20, c40, d20 (each `_cinema` + `_scavenger`), c10 (x50, c10_scavenger), d40 (x70, vic_d40).
- **The MCC tag build merges them at load** `[read]` MCC `scenario_merge_child_scenarios` 0x8733D0, called from `scenario_postprocess` 0x872E60 when not in the editor: for each `child scenarios[i]` (+64, ref at +0), every block of the scenario root is appended to the parent's block with block indices rebased by the parent's count, **except** nine blocks: `player starting locations`, `child scenarios`, `structure bsps`, `skies`, `detail object collection palette`, `scripts`, `globals`, `references`, `source files`. Duplicate object names log an error. Scripts are recompiled afterwards (MCC 0x5AD120, "recompiling scripts after scenarios were merged").
- So placements, palettes, object names, device groups, decals, encounters, cutscene data of the children all become part of the level. A previewer must do the same merge (palette indices and name indices of child placements are child-relative until rebased).
- **Sapien does not merge them** `[read]` MCC Sapien (`haloce_mcc_sapien.exe`, 2026-12-13): the `scnr` tag group (0xA05024, group tag at 0xA05030) has postprocess proc 0x53F2B0 (named `scenario_postprocess`): it fills the object-name pads (only when not for the editor), reads AI conversations (0x53E460), rebuilds `bsp switch trigger volumes` (0x53F0D0) and checks duplicate BSP references — no merge call. Method behind the negative: the `child scenarios` field/block definitions (0xA05154, 0xA05794) and the nine skipped block names have no code references; a scan of the 210 functions that read the global scenario pointer for +0x40/+0x44 accesses gave ~20 functions; the five likeliest were opened and none reads child scenarios (the rest not opened). The only "merged" string (0x936440, in the script compiler 0x567E40) is shared code. So Sapien shows the parent's own placements; the previewer follows Sapien (`scenario_load` leaves Halo CE children out).
- HCEX reads a cache file; no merge was looked for there.

## 2. Object lighting in a level

### 2.1 The data

`render_lighting`, 116 bytes `[read]` HCEX type; same layout as the sbsp material block (round 1) and sbsp +44:

| Off | Field |
|---|---|
| 0 | `ambient_color` rgb |
| 12 | `distant_light_count` (short). MCC uses the pad at +14 as "sample not ready, retry" |
| 16, 40 | `distant_lights[2]`: `color` rgb, then `direction` (the direction the light travels) |
| 64 | `point_light_count` (short), +68 `point_light_indices[2]` |
| 76 | `reflection_tint_color` argb |
| 92 | `shadow_vector` |
| 104 | `shadow_color` rgb |

### 2.2 Who computes what, and when

| Function | MCC | HCEX |
|---|---|---|
| `object_get_cached_render_lighting(object, lod_pixels)` | 0x82F580 | 0x836E6E98 |
| `object_render_state_refresh` | 0x82F860 | 0x836E6A68 |
| `lights_prepare_for_object_static` | 0x7FAEE0 | 0x836FA6A0 |
| `lights_distant_lighting_at_point(flags, point, out)` | 0x7FA2E0 | 0x836FA0C8 |
| `build_distant_lights` | 0x7F8EF0 | 0x836F8E88 |
| `sample_diffuse_texture`, `sample_lightmap` | 0x7FCB50, 0x7FCD30 | 0x836F7840, 0x836F76A0 |
| `structure_test_vector` | 0x897E40 | 0x837448E8 |
| `lights_prepare_for_object_dynamic` | 0x7FADA0 | 0x836F9F78 |

`[read]` all rows, both builds.

- `render_object` (MCC 0x82FDE0, HCEX 0x836E6F18 / `process_rendered_objects` 0x836E71F8) asks for the cached lighting of each rendered object (visible, or hidden but with a parent, or with widgets that need lighting). The cache is the "cached object render states" pool; an object keeps its slot index (object +300 MCC); a new or recycled slot is "dirty".
- **Object flag 0x4000 decides the mode.** Set by `unit_new` and `item_new` (bipeds, vehicles, weapons, equipment, garbage) and by `machine_new` for `elevator` machines `[read]` MCC 0x8D7190, 0x8E89A0, 0x51C150.

| | Without 0x4000 (scenery, light fixtures, controls, sound scenery, non-elevator machines, projectiles) | With 0x4000 |
|---|---|---|
| Static lighting computed | Once, when the slot is dirty (first render or slot reuse); MCC also retries while the pad +14 flag says the textures were not ready | When dirty, and again every frame if `lod_pixels > 400`, every 4th frame if `> 100`, else every 11th (frames since last compute > 0 / 3 / 10) |
| Samples | Centre + 4 corners, averaged | Centre only |
| Applied | Copied | If the slot went unused for more than one frame: copied. Else, only while the object has velocity or is a machine: current moves toward desired by at most 0.03 per colour component per refresh (ambient, reflection tint, both distant colours, shadow colour), directions by `interpolate_normal` max 0.03, shadow vector max 0.012; point-light count/indices copied. Toggle `object_light_interpolate` (MCC 0xC4FD64 = 1) |
| Point lights (`…_dynamic`) | Whenever static is recomputed or the scene index changed | same |

- With no free cache slot both functions run straight into a static buffer.
- First-person weapon: `first_person_weapon_draw` (MCC 0x5CA860, HCEX 0x8369EB70) uses the cached lighting of the **player's unit** with `lod_pixels = FLT_MAX` (refresh every frame) `[read]` MCC.
- Sky: white lighting (round 1).

### 2.3 One sample: `lights_distant_lighting_at_point`

Flags: bit 0 = object flag 0x8000 (elevator machines: "lighting based on what's around"), bit 2 = object tag `flags` bit 2 `brighter than it should be`. The baker calls it with flags 2.

1. `out` = sbsp `default_*` block (sbsp +44, 116 bytes) with `distant_light_count` forced to 2 **if `default ambient color.red != 0`**, else the global `default_object_lighting` (2.5).
2. Ray from the point: `(0, 0, −10)` (down 10 world units). With flag bit 0: four rays tried in order `(−10,0,0)`, `(10,0,0)`, `(0,−10,0)`, `(0,10,0)`; first hit wins. Constants MCC 0xB2850C / 0xB28518, HCEX `lightmap_sample_raycast_down/_sideways`.
3. `structure_test_vector`: `collision_test_vector(flags 0x21, point, ray)` against the structure; then `structure_render_surface_from_point_and_leaf` (MCC 0x897AC0) walks the hit leaf's surface references (`leaves[leaf]` +12 first, +10 count; `leaf surfaces` sbsp +236, 8 bytes: surface index, BSP node index) for a render triangle whose node (`collision bsp[0].bsp3d nodes[node]`, plane at +0) has the hit plane and that contains the point (barycentric test on the three vertex positions); outputs lightmap index, material index, surface index and barycentrics `s`, `t`. If none is found, or the triangle's lightmap has `bitmap = −1`, and the collision result has flag bit 0, the ray restarts 1/4096 of its length past the hit; otherwise the sample fails.
4. Requirements, else fail (return 0, `out` stays the default): material shader type 3 (`shader_environment`) with a `base map`; sbsp has a lightmap bitmap group; lightmap `bitmap ≠ −1`; both bitmaps have pixel data in memory (MCC sets the retry pad when not).
5. Texels (`bitmap_2d_get_pixel(bitmap, uv, lod)` MCC 0x4E73A0: mip = `int((1 − lod) × mipmap_count)` (lod ≥ 1 → 0); texel = `int(size × uv − 0.5)` wrapped; **nearest, no filtering**):
   - `L` = lightmap texel at the interpolated lightmap uv (lightmap vertex +12), lod 1.0.
   - `D` = base-map texel at the interpolated texcoord (vertex +48), lod 0.3 → mip `int(0.7 × mipmap_count)`: an averaged surface colour. Bitmap index = material `shader permutation` mod bitmap count.
6. `N` = normalised barycentric blend of the three vertex normals. `R` = each vertex's incident radiosity vector normalised, blended, normalised again. `a` (accuracy) = barycentric blend of the three vectors' lengths.
7. `build_distant_lights(flags, N, D, R, a, L, out)`.

Compressed vertex types are handled in the code but MCC only has uncompressed data (round 1).

### 2.4 `build_distant_lights`

Constants (same in both builds): `object_light_ambient_base = 0.03`, `object_light_ambient_scale = 0.4`, `object_light_secondary_scale = 1.0` (MCC 0xC4FD58..60, HCEX 0x84176F00..08). `b = 0.299 L.r + 0.587 L.g + 0.114 L.b` (`real_rgb_color_brightness` MCC 0x4E6B40).

```
ambient            = L * 0.4 + 0.03
distant_light_count = 2
distant[0].color   = L
distant[0].dir     = -R                      (travels from the light into the surface)
distant[1].color   = D * 1.0 * b             (bounce off the ground)
distant[1].dir     = N                       (travels up along the surface normal)
reflection_tint.a  = clamp01(b * 1.5 + 0.25)
reflection_tint.rgb = clamp01(D * 3 + 0.5) * clamp01(L * 2 + 0.25)
k = pow(a, 0.25)
sx, sy = distant[0].dir.x * k, distant[0].dir.y * k ;  len = sqrt(sx² + sy²)
if len >= 0.707:  sx, sy *= 0.707 / len ;  sz = -0.707
else:             sz = -sqrt(1 - len²)
shadow_vector      = (sx, sy, sz)            (never flatter than 45°)
shadow_color.c     = clamp((1 - distant[0].color.c * 1.3) + (1 - a) * 0.5, 0.03, 1)   per component
```

With flag bit 2 (`brighter than it should be`): `brighten(ambient, 0.2)`, `brighten(distant[0].color, 0.3)`, `brighten(distant[1].color, 0.2)`, `brighten(reflection_tint.rgb, 0.5)`, `reflection_tint.a = 1`. `brighten(c, f)` (HCEX 0x836F8268): `m = max(r,g,b)`; scale = `1 + f`; if `m == 0` scale 1; else if `m × scale > 1` scale = `1/m`; else if `m × scale < f` scale = `f/m`. Kit `[tag]`: the flag is set on 47 of 81 weapons, 5 equipment, 1 scenery, 1 vehicle.

A brightly lit floor gives a near-white `shadow_color` (little shadow) and a strong key light; an inaccurate radiosity direction (`a` small) weakens the shadow further.

### 2.5 No hit: the defaults

- Dynamic-mode objects: the sample's starting value stays: sbsp `default_*` if `default ambient color.red != 0`, else the global default.
- Static-mode objects: if the centre fails, lighting is zeroed, the four corner samples run, and if none hits the last sample's default is copied: same result.
- Global `default_object_lighting` `[read]` MCC 0xB28498, HCEX: ambient (0.2, 0.2, 0.2); distant 0 colour (1, 1, 1) direction (−0.577, −0.577, −0.577); distant 1 colour (0.4, 0.4, 0.5) direction (0, 0, 1); no point lights; reflection tint a 0.5, rgb (1, 1, 1); shadow vector (0, 0, −1); shadow colour (0, 0, 0). This is the previewer's present "no level" stand-in; distant 1 is slightly blue and points up.
- sbsp defaults in the kit `[tag]`: 54 of 96 sbsps have a non-zero `default ambient color`; 6 distinct sets. Typical (a10a…f, a50_control): ambient 0.2; distant 0 colour 0; distant 1 colour 0.4 direction (0, 0, −1); reflection tint (0.5; 1, 1, 1); shadow vector (0, 0, −1); shadow colour 0. a10_space: ambient (0.176, 0.18, 0.145), distant 0 (0.467, 0.478, 0.314) down, distant 1 (0.184, 0.184, 0.259) up. a30_a, a30_b, bloodgulch: all zero (global default applies). `distant light count` is 0 in the tags; the code forces 2.
- Where a material has no lightmap (round 1: the `−1` lightmap element, transparent or the five lightmap-less sbsps) the sample fails and the default applies. Objects over transparent floors or water get the default unless the ray continues through to a lit surface (step 3).

### 2.6 Static mode: five samples

`[read]` both builds. Samples at the bounding-sphere centre and at centre + `(±0.70710677 r, ±0.70710677 r, 0)`, `r` = object bounding radius. Hits are summed (ambient, reflection tint, both colours, both directions, shadow colour, shadow vector); with more than one hit the sums are divided by the hit count and the three directions renormalised (if longer than 0.0001); with one hit it is used as is.

MCC only: an object whose tag is `cinematics\scenery\planets\halo_closeup\halo_closeup` gets `distant[0].color = 0.15` after static lighting `[read]` MCC 0x7FAEE0.

### 2.7 Point lights on objects

`lights_prepare_for_object_dynamic` + `find_point_lights_for_object_in_cluster` `[read]` MCC 0x7FADA0, 0x7F94E0; HCEX 0x836F9F78, 0x836F8C60. Over every cluster the object occupies, every light in the cluster's light partition: skipped if it has no rasterizer slot this frame, or it is attached to this object and its light tag has flag bit 2 `don't light own object`. Kept if `distance(centre, light) < light.radius + object radius`. Score = `brightness(light colour) × (1 − d²/radius²)`; the best two are kept. Indices are remapped to this frame's rasterizer light list.

### 2.8 Vertex-shader constants the model shaders get

`rasterizer_dx9_set_model_lighting` `[read]` MCC 0x8403E0 (called from the model begin, MCC 0x851440, with the lighting at parameters +16). Registers c15–c25 (`VERTEXLIGHT_OFFSET 15`, 11 registers `[src]`):

| Register | Value |
|---|---|
| c15 / c18 | point light i position; w = `1 / radius²` |
| c16 / c19 | point light i forward; w = spot A |
| c17 / c20 | point light i colour; w = spot B |
| c21, c22 | `distant[0].dir`, `distant[0].color` (zero if `distant_light_count < 1`) |
| c23, c24 | `distant[1].dir`, `distant[1].color` (zero if count < 2) |
| c25 | `ambient_color` |

- Unused point-light slots are zero. Spot terms: with light definition run-time values `p` (+28) and `q` (+32) in the `light` tag's pad (not traced; cosines of falloff and cutoff `[inferred]`): `p == −1` → A = 0, B = 1; else A = `1/(p − q)`, B = `−q/(p − q)`.
- A debug ambient override (MCC 0xC55170 > 0) zeroes everything and sets c25.
- `model.vsh` `[src]`: `D0 = ambient + Σ point + max(dot(N, −dir0), −dot(N, −dir0) × translucency) × color0 + dot(N, −dir1) × color1` (clamped at 0).
- `reflection_tint_color` multiplies `shader_model` perpendicular/parallel tint (alpha scales brightness) `[read]` MCC 0x852CA0 lines using parameters +92..+104. `shadow_vector/color` feed 3.

### 2.9 Baked copies of the same function

- sbsp material `ambient color … shadow color` (material +40): the lightmapper fills it with `lights_distant_lighting_at_point(2, material.centroid, material + 40)` for every lightmapped material after building lightmaps `[read]` MCC 0x898830 (`intermediate_radiosity.c`). That is the lighting transparent structure surfaces carry (round 1, 8.1).
- Particles: a third consumer (MCC 0x7F9BE0, callers in the particle code) returns the lightmap colour + 0.1 and the base-map colour under a point. Noted for the effects round.

### 2.10 Consumers of the sbsp and sky lighting fields (carry-over 10)

| Field | Run-time consumer |
|---|---|
| sbsp `default ambient color … default shadow color` (+44) | `lights_distant_lighting_at_point` only, as the fallback (2.3 step 1) `[read]` both |
| sbsp material lighting (+40) | Transparent structure geometry (round 1); written by the baker |
| sky `indoor/outdoor ambient radiosity color/power` | **None in the game.** Only the lightmapper: `[read]` MCC 0x89EA10 (`radiosity.c`). Checked: every caller of `scenario_get_sky` (render_sky, atmospheric fog, planar fog ×2, find camera, radiosity) and every `tag_get('sky ')` site in MCC |
| sky `lights[]` `color`, `power`, `test distance`, `direction`, `diameter`, `flags` | Lightmapper only (same function). At run time only `lens flare`, `lens flare marker name` and `direction` are read, by `render_sky` (round 1) |

Object lighting in a level therefore comes from the lightmap and vertex radiosity under the object, never from the sky tag.

## 3. Object shadows on structure

Pass 7 of round 1 (`shadows` marker). `[read]` MCC `render_object_shadows` 0x830AD0 → `render_object` 0x82FDE0 (shadow branch) → rasterizer 0x85C8A0 (begin), 0x85D2C0/0x85D370 (model), 0x85D740 (convolve), 0x85CC60 (environment draw), 0x85D230 (end). HCEX `render_object` 0x836E6F18, `render_object_shadow_begin` 0x836E61C0, `render_object_shadow_end` 0x836E63E8, `structure_render_shadow` 0x837C7010.

### 3.1 Who casts

A rendered object casts when all hold:
- it is not the first-person camera object;
- object flag 0x40000 is clear. Set by: tag flag `does not cast shadow`; **all scenery, sound scenery and devices** (their `new` procs); placed equipment. MCC clears it again for tags with `cast shadow by default` (1.4). Kit `[tag]`: that flag is on one vehicle tag and no scenery, so in shipped levels **only bipeds, vehicles, weapons and non-placed items cast shadows**;
- it is not hidden, or has a parent;
- `lod_pixels > 30` and `1 − brightness(shadow_color) > 0.19`.

Strength: `fade = clamp01((lod_pixels − 30) / 15) × clamp01((1 − brightness(shadow_color) − 0.19) / 0.11)`; for bipeds and vehicles with active camouflage `fade ×= 1 − camo`. Colour sent = `lerp(white, shadow_color, fade)`.

### 3.2 Projection and passes

- Shadow matrix: origin = bounding-sphere centre, up = `shadow_vector` (2.4), forward = any normalised perpendicular. Radius `r` = object bounding radius.
- **Shadow map**: target 3, 128×128, cleared to 0. The object's models are redrawn with `model_shadow.vsh` (33) + `fx/model_shadow.psh` (46): orthographic along the shadow vector, c13–c14 = forward and left axes ÷ r with the centre subtracted, c15 = (0,0,0,0.5), c16 = (0,0,0,1). State: colour write RGB, no blend, alpha test ref 127 with the base map (cut-outs), depth test off, cull none for two-sided shaders else CCW.
- **Blur**: on by default (MCC 0xC55176 = 1): `fx/shadow_convolve.psh` (45) from target 3 into target 4 (128×128).
- **Onto structure** (`structure_render_shadow`): structure surfaces (max 4096) inside the box ±r across the shadow axes and from −0.5 r to +4 r along the shadow vector are redrawn with `environment_shadow.vsh` (19) + `fx/env_shadow.psh` (47):
  - texture 0 = the shadow map (border address, border colour 0, linear); texture 1 = `rasterizer data.linear corner fade` (clamp);
  - c13/c14 = shadow uv (`0.5 ± 0.5 × axis·(P − centre)/r`), c15 = fade forward `up·(P − centre)/(4 r)`, c16 = fade reverse `−up·(P − centre)/(0.5 r)`, c17 = shadow axis; `D0.a = dot(−axis, surface normal)`;
  - pixel constant c0 = `1 − colour sent`;
  - state: blend ZERO, INVSRCCOLOR (destination × (1 − source)), depth EQUAL, no depth write, alpha test > 0, colour write RGBA, cull CCW, stencil mode 2 (draw only where stencil = 0).
- It multiplies the lightmap result before the diffuse-texture multiply (pass 7 precedes pass 10). Shadows fall only on opaque structure, never on objects.

## 4. Detail objects

Pass 20. `[read]` MCC `structure_render_detail_objects` 0x891C10, `_rasterizer_detail_objects_begin` 0x843B80, `_rebuild_vertices` 0x844270, `detail_object_build_vertices` 0x844470, `_draw` 0x843CF0, z-reference lookup 0x8916D0; HCEX 0x83711A30, 0x83712C28 and types.

### 4.1 Storage (`sbsp.detail objects[0]`, 64 bytes; all typed, big-endian)

| Block | Element | Fields |
|---|---|---|
| `cells` (+0) | 32 | `cell x`, `cell y`, `cell z` (shorts), `offset z` (short), `valid layers flags` (long), `start index` (long), `count index` (long) |
| `instances` (+12) | 6 | `position x/y/z` (unsigned bytes), `data` (byte), `color` (word, r5g6b5) |
| `counts` (+24) | 2 | `count` (word) |
| `z reference vectors` (+36) | 16 | i, j, k, l (floats) |
| +48 | byte | run-time "valid" (bit 0) / "rebuild" (bit 1); 0 in the tag |

Verified on a30_a and a30_b `[tag]`: cells are sorted ascending by (x, y, z) (the code binary-searches them); `start index` is the running sum of counts; `count index` is the running number of set layer bits; one `counts` and one `z reference vectors` element per (cell, layer); Σ counts = instance count.

### 4.2 Decode

For a cell `c`, layers are the set bits `i` of `valid layers flags` taken in ascending order with ordinal `k = 0, 1, …`:

```
layer i            → scenario.detail object collection palette[i]  (a detail_object_collection)
count              = counts[c.count_index + k]
first instance     = c.start_index + Σ counts of this cell's earlier layers
zref (i,j,k,l)     = z reference vectors[c.count_index + k]     (zero vector if the block is empty)
cell_z             = c.cell_z + c.offset_z / 255

instance (px, py, pz, data, color):
  fx, fy, fz = px/255, py/255, pz/255
  world.x = 8 * c.cell_x + 8 * fx
  world.y = 8 * c.cell_y + 8 * fy
  world.z = 8 * cell_z + 8 * (zref.l + zref.i*fx + zref.j*fy + zref.k*fz)
  type    = (data >> 4) % collection.types.count
  frame   = type.first_frame_index(+34) + (data & 15) % type.frame_count(+35)     (run-time bytes in the type's pad)
  rgb     = r5g6b5 expanded to 8 bits with bit replication, alpha 255
```

Cells are 8 world units; the z reference vector is a plane fitted to the ground in the cell, so the byte z is a small offset from it. The collection's `global z offset` is not applied at draw (baked or unused).

Vertex: 20 bytes: position float3, colour dword, data dword = bytes (corner, type, frame, 1); six vertices per instance with corners 0,1,2,0,2,3.

### 4.3 Which cells, and the draw

- Only with exactly one local player.
- Camera cell = `int(camera / 8 − 0.5)` per axis (truncation). Drawn: cells with x and y within ±1 and `|cell_z − camera_z| ≤ 1`: at most 27 per layer. Rebuilt only when the camera cell changes. Cap 4096 instances per frame (error "too many detail object submitted for frame").
- State: cull none; colour write RGB; blend SRCALPHA, INVSRCALPHA; no alpha test; depth test GE, no depth write; fog off; sampler 0 clamp/linear.
- Shaders: vertex `detail_object_type0` (3) or `type1` (4) = 3 + `collection type` (0 screen-facing, 1 viewer-facing); pixel `fx/eff_normal_tint_alpha_blend.psh` (98); vertex declaration 11; texture 0 = collection `sprite plate`.
- Constants: c13 = (255.01, 0, 1, 1); c14 = (8, 8, 8, 0.4); c15–c18 corner data (1,1,0.5,0), (0,1,−0.5,0), (0,0,−0.5,1), (1,0,0.5,1); c19 + type = (`far/(far − near)`, `−1/(far − near)`, `bitmap width × size`, `bitmap height × size`) from the type's `near/far fade distance` (+48, +52) and `size` (+56), bitmap = the sprite plate bitmap of the type's sequence; c29 + n = sprite n's (left, top, right − left, bottom − top), sprites of all sequences in order.
- Fade `[src]`: `D0.a = view depth × c19.y + c19.x` = `(far − depth)/(far − near)`.

### 4.4 Difference from the previewer's collection view

The shaders and per-type constants are the same. For baked data: position, type, frame and colour come from the instance as above (no Sapien colour formula, no random placement); the layer picks the collection through the scenario palette; the cell window and distance fade limit what shows. A previewer can draw every cell.

Kit `[tag]`: only 4 of 96 sbsps have detail objects (a30_a 282 cells / 89,233 instances; a30_b 394 / 108,624; c10_exteriora 85 / 19,710; one more); only layer 0 is used in a30. Scenario palettes: a30 2, c10 2, d20 2, a50, b30, b40, c40 1 each, digsite spasm 5.

## 5. Decals

### 5.1 The two blocks

| | `scenario.decals` (+936) | `sbsp.runtime decals` (+600) |
|---|---|---|
| Element | 16 bytes, typed: `decal type` (short, `decal palette` index), `yaw`, `pitch` (signed bytes), `position` | 16 bytes, **little-endian**, untyped: `position` (float3), palette index (byte @12), unused, `yaw` (@14), `pitch` (@15) |
| Read by the game | **No.** No instruction in MCC `.text` addresses scenario +936 (scan of every add/lea/mov/cmp/push operand for 0x3A8; the hits are unrelated network code) | Yes |
| Cluster index | none | `clusters[c]` pad +12: first runtime decal index (short), +14: count (word), little-endian |

Relation, verified on a30 and bloodgulch `[tag]`: same palette index, yaw and pitch; `runtime.position = scenario.position − 0.1 × direction`, with `direction = (cos yaw × cos pitch, sin yaw × cos pitch, sin pitch)`, `yaw = byte × π/127` (0.02473695), `pitch = byte × (π/2)/127` (0.012368475). Counts: a30 117 scenario vs 116 runtime (33 + 83 over its two BSPs); bloodgulch 8 vs 8. So runtime decals are the scenario decals pulled 0.1 back along their direction and grouped by cluster, per BSP.

**Loose-tag state** `[tag]` (all 96 sbsps): 55 have runtime decals; in only 12 do the cluster ranges add up to the decal count (unused clusters have first = −1); in the other 43 (every campaign sbsp with decals, plus longest and putput) all cluster ranges are zero. `structure_decals_update` creates decals only from cluster ranges and nothing in MCC tag_test rebuilds them (scan for sbsp +600: only the three decal functions and the disconnect). As read, the tag build shows placed decals only on those 12 sbsps (open question 3). A previewer should build from the scenario `decals` (merged with children, 1.8) or from all runtime decals ignoring cluster ranges.

### 5.2 Creation at run time

`structure_decals_update(old_pvs, new_pvs, cluster_count)` `[read]` MCC 0x894A80, HCEX 0x837E2E00, called each tick from `objects_update`: a cluster with runtime decals that leaves the combined PVS has its permanent decals deleted; one that enters it (or every one after a BSP load) gets, per runtime decal, `decal_new(definition = scenario.decal palette[index], position, direction(yaw, pitch), radius_modifier 1.0, permanent = true, sequence −1)`.

`decal_new` `[read]` MCC 0x5209D0, HCEX 0x83742E78:
- Skipped when the environment-decals toggle is off unless the decal is permanent with `layer = 3` (alpha-tested).
- For permanent decals the local random seed is set to `bits(x) ^ bits(y) ^ bits(z) ^ 0xDEADC0DE` and restored after, so radius, rotation, colour and sprite are **stable per position**.
- Ray: `collision_test_vector(0x100061, position, direction)`: the direction is unit length, so the surface must lie within 1 world unit (0.1 back-off + 0.9). Must hit structure (`collision.type == 2`), and decal `flags` bit 4 `water effect` must be clear.

`decal_new_from_collision` `[read]` MCC 0x520BC0 (1289 lines; structure and constants read, arithmetic not transcribed), loops along `next decal in chain` (+8):

| Step | Rule and `decal` fields |
|---|---|
| Orientation | `flags` bit 3 `no random rotation` clear, or the direction not into the surface: random angle about the surface normal. Set: aligned with the direction projected on the surface; with bit 5 `SAPIEN- snap to axis` the dominant axis is used |
| Sprite | Forced sequence if given; in the editor with bit 6 an incrementing counter; else random. Sequence/sprite of `map` (+216) |
| Radius | random in `radius` (+24, +28) × radius modifier |
| Extent | `decal_sprite_get_bounds` (MCC 0x523320): sprite rectangle × radius ÷ run-time `maximum sprite extent` (+252); bit 8 `preserve aspect` corrects by sprite and bitmap aspect |
| Projection | `decal_projection_create` (MCC 0x522E70): basis, plane, dominant axis, four corner points, uv axes |
| Clipping | `decal_clip_to_surface` (MCC 0x51F9C0) clips the quad against each collision-BSP surface polygon reached from the hit surface (surface queue), up to 1024 vertices |
| Wrapping | By `type` (+2), table MCC 0xA4D700 (min wrap angle°, min skip angle°, radius exclusion ×, wrap): scratch, splatter, burn = (40, 110, 1.5, on); painted sign = (10, 10, 1.5, off). With wrap on, neighbouring surfaces across edges get their own projection and clip while the angle between planes stays under the limits |
| Datum | `decal_insert(cluster, layer (+4))`; lifetime random in `lifetime` (+120), decay in `decay time` (+128) (permanent decals never expire); intensity random in `intensity` (+44); colour random between `color lower/upper bounds` (+52, +64) with flags bits 1–2 (hsv, more colours) |
| Chain | bit 0 `geometry inherited by next decal in chain` reuses the geometry |

### 5.3 Draw

`rasterizer_decals_begin(layer)` / `_draw(cluster)` / `_end`, per rendered cluster, layers in round 1's order. `[read]` MCC 0x842880, 0x842B50, batch flush 0x843760, vertex fill 0x8433A0.

- Common state: cull CCW; blend on; depth test GE; no depth write; fog off; sampler 0 clamp/linear.
- Layer 3 (alpha-tested): alpha test ref 127, stencil mode 4. Other layers: alpha test off.
- Per batch (same blend function, map, bitmap index): colour write RGBA for `framebuffer blend function` (+192) 1 or 2, else RGB; blend state from that function (standard set); texture 0 = `map` at the decal's bitmap index; vertex declaration 10, vertex shader `decal` (2); pixel `fx/decal_shader.psh` with a branch constant: function 0 alpha blend → w; 1 multiply or 5 component min → y; 2 double multiply → z; 3, 4, 6 → x; 7 alpha-multiply add → none.
- Vertex colour = decal rgb, alpha = `~((intensity × alpha + 127) >> 8)`: the shader fades with `1 − col.a` `[src]`. Vertices carry world positions and final uvs; `decal.vsh` zeroes `D1` when the vertex is fully atmospheric-fogged.
- `flags` bit 9 (MCC blood setting) can suppress a batch.

## 6. Lights and lens flares

### 6.1 Light fixtures

- A light fixture is a device object. `light_fixture_place` `[read]` MCC 0x51C050, HCEX 0x837E99B0: `device_add_scenario_information`, then copies `color`, `intensity`, `falloff angle`, `cutoff angle` into the datum. `light_fixture_new` and `light_fixture_update` are empty in both builds (MCC 0x51C030, 0x51C0C0). **No reader of the copied values was found** (only these functions were read; not a full scan). Kit `[tag]`: all 281 a50 fixtures have colour 0 and intensity 0; 945 fixtures in 15 scenarios.
- The light it shows is its tag's `attachments` (light tags) like any object, already handled per object by the previewer, driven by device functions (10): `power` usually scales the light.
- Light fixtures are created per BSP (1.2) and never cast shadows.

### 6.2 Which lights light structure

`lights_preprocess_scene` `[read]` MCC 0x7FB590, HCEX 0x836F94E8 (pass 2 of round 1):
- Lights live in one pool (max 896 per map); sources are object attachments and effects. There is no scenario or sbsp light placement block; level lighting is lightmaps plus object-attached lights.
- Per frame the lights in visible clusters are gathered (max 128). A light whose tag has `flags` bit 0 `dynamic` gets a radius `radius × lerp(radius modifier)` and is submitted to the rasterizer (`rasterizer_light_submit` MCC 0x83AC00; position, forward, up, colour, radius). Others only submit their lens flare. Unit active camouflage dims its lights unless light flag bit 5.
- **Diffuse** `lights_render_diffuse` `[read]` MCC 0x7FC690 (pass 8): per submitted light, structure surfaces within its bounding sphere (whole sphere if cutoff ≥ 90°, else a sphere around the cone) are redrawn by `_rasterizer_environment_diffuse_lights_*` (MCC 0x8484C0, 0x847FA0, 0x8486F0): vertex `environment_diffuse_light` (9), pixel `fx/env_diffuse_lights.psh` (4); textures 0 bump map, 1 the light's `primary cube map` (gel), 2 `rasterizer data.distance attenuation` (border), 3 `vector normalization`; c13–c17 light position/half inverse radius and gel transform; blend **ONE, ONE**, depth EQUAL, no depth write, alpha test > 0, colour write RGB. Confirms round 1's "additive into the lighting buffer".
- **Specular** `lights_render_specular` MCC 0x7FC880 (pass 12): `fx/env_spec_light_bumped.psh` (41), or `_flat` (40) when the shader has `bump map is specular mask`; vertex `environment_specular_light` (20) or `_spot_light` (21). Bodies not read further.
- Dynamic lights also light objects as point lights (2.7).

### 6.3 Lens flares: three sources, one queue

`rasterizer_lens_flare_submit` `[read]` MCC 0x839890. Parameters: definition, position, compressed direction and up, colour (argb bytes), scale, window, and an identity used for the occlusion history slot:

| Source | Submitted by | Position / direction | Colour, scale | History slot |
|---|---|---|---|---|
| Object or effect light | `lights_preprocess_scene` | Attached: one per marker instance (up to 8) of the light's marker; free: the light position | Light colour; alpha = camouflage fade; scale 1 or marker scale with flare flag bit 6 | Per light (896 × windows) |
| Structure marker | `rasterizer_lens_flare_submit_for_cluster` MCC 0x839B60, for each rendered cluster's range `first lens flare marker index`, `count` (cluster +64, +66; typed, big-endian) | Marker `position`; direction = signed bytes ÷ 127, normalised; up = a perpendicular; flare = `sbsp.lens flares[marker.lens flare index]` | White, scale 1 | Marker index + 8 (max 65,536 markers) |
| Sky light | `render_sky` → `lights_queue_lens_flare` MCC 0x7FC160 (max 8 queued, flushed at the end of `lights_preprocess_scene`) | camera + direction × 1023.875 (round 1) | White, scale 1 | Index 0–7 |

Submit filters: lens flares enabled, one window; flare `flags` (+48) bit 3 `only render in third person` drops it in first-person submits, bit 2 `only render in first person` otherwise; `far fade distance` (+28) non-zero and not greater than the flare's view depth → dropped; zero alpha → dropped; max 1024 per frame.

### 6.4 Occlusion and draw

- Occlusion pass 6, `rasterizer_lens_flares_submit_occlusion_tests` `[read]` MCC 0x83A9A0: per queued flare a test quad of `occlusion radius` (+16) centred by `occlusion offset direction` (+20): 0 toward viewer = `position − camera forward × radius`; 1 marker forward = `position + direction × radius × √2`; 2 none = position. Flares from first-person weapon markers (window byte bit 7) are tested inside the first-person depth range (the same depth-range call the model path makes for first-person geometry). The result feeds the per-identity history byte.
- Draw pass 23, `rasterizer_lens_flares_draw` `[read]` MCC 0x839E40 (structure read; per-reflection maths not transcribed): brightness = history ÷ 255 (1 with flag bit 1 `no occlusion test`) × distance fade `clamp01((depth − far)/(near − far))` × alpha; three angle factors from `falloff/cutoff angle` (run-time cosines at +8, +12) against view and flare direction; then each `reflections` element (128 bytes) with its radius, brightness and scale functions, tint and animation.
- **Difference for level-placed flares**: none in the draw or the test. Only the submission differs (table above): markers are white, scale 1, carry a direction from the tag (so `marker forward` offsets and the angle falloff work), exist per rendered cluster, and keep a history slot per marker.
- Kit `[tag]`: 55 of 96 sbsps have markers; d40h has 4,616 markers, all `lens flares\fluorescent glow`, cluster ranges summing to the marker count. a30 and bloodgulch have none. Bloodgulch's sky has one light (`sky\clear afternoon\sun`, direction yaw 0.175 pitch 0.698 rad).

## 7. Effects and ambient things

| Thing | At rest |
|---|---|
| Sound scenery | An object of type 11 per placement (40-byte datum, no extras), created with the non-scenery types, flag 0x40000. No `place` proc. Usually no model; Sapien shows a placeholder. Kit: 890 placements |
| Object attachments, widgets | Created in `object_new` (`attachments_new`, `widgets_new`) for every placed object: looping lights, effects, particle systems, sounds, antennas, flags, glows. Already per object in the previewer |
| Creation effect | Object `creation effect` (+160) fires once at creation |
| Scenery animation | Scenery with an animation graph plays a random permutation of its first animation (`scenery_new`, `scenery_update` MCC 0x80A820) |
| Scenario-level effects | **None.** The `scenario` definition has no effect or looping-effect placement block `[tag]`; effects in a level come from objects, scripts and the engine. Weather and wind are per cluster (round 1) |
| Device effects | Device `open/close/opened/closed/depowered/repowered/delay` effects fire on transitions only |
| `scavenger hunt objects` (scenario +292, MCC) | Present in the `_scavenger` child scenarios; not traced |

## 8. AI and scripted spawns

- `ai_place` → `encounters_create_for_new_map` `[read]` MCC 0x4B1430 → 0x4D2FB0, HCEX 0x836E7700 → 0x8370E428: for every encounter whose `flags` (+32) bit 0 **`not initially created`** is clear, `encounter_create(encounter, −1, −1)`. (The flag is inverted from the brief: encounters are created unless flagged.)
- `encounter_create` `[read]` HCEX 0x8370DEF8 (MCC 0x4CED80 not compared): per squad, actor count by difficulty: easy and normal `normal diff count` (+124); hard the mean of the two; impossible `insane diff count` (+126). Each actor is placed by `encounter_place_actor` at one of the squad's `starting locations` (28 bytes: position, facing, …). Leader selection uses the actor type and the global random seed. Two encounter names are special-cased (`cryo_tech`, `fetch`).
- Everything else comes from scripts (`ai_place` script function → `encounter_create` with a squad or platoon), so most AI is absent at load.
- Kit `[tag]`: encounters and actors present at load on normal: a10 2 of 39 encounters (2 actors), a30 1 of 22 (3), c20 3 of 81 (28), c40 1 of 67 (4), d20 1 of 62 (6); a50, b30, d40 none; b40 and c10 one empty encounter each. A static preview of a campaign level shows almost no AI.
- Players: `player starting locations` are spawn points, not objects. Bipeds that stand in a level at load are the `bipeds` placements: 542 in the kit, of which 377 are `not placed automatically` and 330 carry the `dead` flag (corpses).
- Sapien: has marker tags `ui\editor\markers\{normal,fire,move}` `[read: strings]`; how it draws starting locations was not read.

## 9. LOD, draw distance, fade

- `object_get_level_of_detail_pixels` `[read]` MCC 0x82F700, HCEX 0x836E60B0: `pixels = 2 × radius × (viewport height / 2 / tan(vfov/2)) / max(|view depth|, 0.1)` (`render_frustum_sphere_diameter_in_pixels` MCC 0x82AAB0; the scale is frustum +392 = projection yy × height × 0.5, MCC 0x827C90). Radius = bounding radius × 1 at model quality 2 (MCC default 0xC551A8 = 2), × 0.5 at 1, × 0.25 at 0. In a cinematic, objects with flag 0x400000 return FLT_MAX.
- `render_model` `[read]` MCC 0x7DC9B0, HCEX 0x83799258. Run-time array `detail_cutoff_pixels[5]` at gbxmodel +8, index 0 = super low … 4 = super high:
  - the model is drawn only if `pixels ≥ cutoff[0]` (or a force flag);
  - level = highest `n` in 4..1 with `pixels ≥ cutoff[n]`, else 0; geometry index = `permutation[+64 + 2 × level]` (`super low … super high`); permutations fall back along equal indices.
- The tag stores the five cutoffs in the opposite order (`super-high` first; cyborg 400, 250, 120, 50, 5; warthog 250, 120, 80, 50, 0 `[tag]`), so the loader must reverse them `[inferred]`: with the file order the draw test would be `pixels ≥ 400`. The reversing code was not read.
- **MCC forces the highest level**: after the search, `if (model.node_list_checksum != 0x0206A16D) level = 4` `[read]` MCC 0x7DCD14 (`cmp [esi+4], 0x206A16D; cmovnz`). The only kit model with that checksum is `levels\a10\devices\cryotube\cryotube` `[tag]`. HCEX has no such test. So in MCC every other model draws at super-high detail at any distance; only the cull test `pixels ≥ cutoff[0]` remains (5 px for the cyborg, 0 for most).
- Object culling: `find_rendered_objects` (HCEX 0x836E5D60; MCC in `render_objects` 0x830B60) collects objects from visible clusters by render bounding sphere (object `render bounding radius` +260 if set, else bounding radius) against the frustum; cap **512** in MCC ("MAXIMUM_RENDERED_OBJECTS exceeded"), 256 in HCEX.
- No distance fade of objects was found in these functions; the only distance effects are the cutoff cull, the shadow fade (3.1), lighting refresh rate (2.2) and fog.

## 10. Device machines and controls at rest

`[read]` HCEX `devices_initialize_for_new_map` 0x837B54E8, `device_add_scenario_information` 0x837B5B60, `device_preprocess_node_orientations` 0x837B4C88, `device_export_function_values` 0x837B4AA0; MCC `device_add_scenario_information` 0x51C6E0 (called identically; body not compared).

1. One device group datum per `scenario.device groups[i]` (52 bytes: name, `initial value` @32, `flags` @36 {can change only once}): value = `initial value`.
2. Per device placement:
   - `power group ≠ −1` → that group; else a private group with value **0 if placement flag bit 1 `initially off`, else 1**.
   - `position group ≠ −1` → that group; else a private group with value **1 if bit 0 `initially open`, else 0** (bit 2 `can change only once` carried).
   - `device.power = power group value`; `device.position = position group value` (actual = desired at load: no transition).
   - bit 3 `position reversed` → device flag 1; bit 4 `not usable from any side` → device flag 2.
3. Pose, from the object's `animation graph` → `DEVICES[0].animations` (index list at +84):
   - animation 0 (position): `p = position`, or `1 − position` with the reversed flag; frame = `p × (frame_count − 1)`, or `p × frame_count` with device tag `flags` (+380) bit 0 `position loops`; applied as an overlay, interpolated between frames unless bit 1 `position not interpolated`;
   - animation 1 (power): frame = `power × frame_count`, overlay.
4. Functions: device `A in … D in` (+408…): 1 power, 2 |power velocity| ÷ max, 3 position, 4 |position velocity| ÷ max, 5 locked, 6 delay. These drive attachment lights and shader functions.

So a door with no groups and no flags shows position 0 (closed) at power 1; `initially open` shows the last frame. Automatic doors (machine flag bit 0 clear) open only when a unit is near, which a still preview has not. Kit `[tag]`: of 1611 machines, 658 have no flags and no groups; 345 are `initially off` (flags 2 or 3); 133 use both groups; a30's `bridge_control_position` group starts at 0 with `can change only once`.

## 11. Kit data check

`[tag]` after merging nothing (parent scenario only; a30 has one child, `a30_scavenger`).

| | `levels\a30\a30` (campaign) | `levels\test\bloodgulch\bloodgulch` |
|---|---|---|
| `type` | 0 solo | 1 multiplayer |
| skies / structure bsps | 2 / 2 (a30_a, a30_b) | 1 / 1 |
| child scenarios | 1 | 0 |
| object names | 61 | 0 |
| scenery / palette | 702 / 15 | 47 / 19 |
| bipeds / palette | 21 / 5 | 0 / 1 |
| vehicles / palette | 31 / 6 | 28 / 5 |
| equipment / palette | 61 / 5 | 0 / 0 |
| weapons / palette | 19 / 4 | 0 / 0 |
| device groups | 2 | 0 |
| machines / controls / light fixtures | 4 / 1 / 0 | 0 / 0 / 0 |
| sound scenery / palette | 124 / 6 | 2 / 1 |
| player starting locations / profiles | 2 / 2 | 72 / 0 |
| netgame flags / equipment / starting equipment | 0 / 0 / 0 | 191 / 37 / 2 |
| decals / decal palette | 117 / 3 | 8 / 4 |
| detail object collection palette | 2 | 0 |
| encounters (created at load) | 22 (1; 3 actors on normal) | 0 |
| sbsp detail cells / instances | a30_a 282 / 89,233; a30_b 394 / 108,624 | 0 |
| sbsp runtime decals (cluster ranges) | 33 + 83 (all zero) | 8 (valid: one cluster, 4 + another 4) |
| sbsp lens flare markers | 0 | 0 |
| sbsp default lighting | all zero | all zero |

Field checks:
- a30 `not placed`: scenery 700 × 0, 1 × 1, 1 × 17; bipeds 14 placed (all `dead`, vitality 0) and 7 not placed; **all 31 vehicles not placed automatically and named** (scripts create the Pelicans, dropships, lifepods, Warthog); equipment and weapons all placed; `desired permutation` 0 everywhere.
- a30 weapons: `rounds left`/`loaded` such as 60/2, 120/25; flags 0.
- a30 machines: one with `position group` 1 (`bridge_control_position`, initial 0); the control has `power group −1`, `position group 1`, flags 4.
- a30 object names pad: `lz_cship` → (type 1, index 0), `bridge_control` → (type 8, index 0), little-endian.
- bloodgulch vehicles: palette mp_warthog, scorpion_mp, ghost_mp, rwarthog, banshee_mp; spawn flags 0xF00 or 0xF0F; teams 0/1. Netgame equipment: all 37 are type (12 `all games`), no levitate. Netgame flags: 2 ctf flags, 2 + 2 teleporters, 9 ball spawns, 5 race track, 16 race vehicle, 155 hill.
- Placement pad +32 (on-BSP bits) is zero in both.
- Kit totals (59 scenarios): scenery 8,851; machines 1,611; light fixtures 945; sound scenery 890; equipment 737; vehicles 547; bipeds 542; weapons 309; controls 80; decals 3,735; `desired permutation` non-zero on 25 placements (bipeds mostly, values up to 100).

## 12. MCC against the Xbox 360 build, this round

| Item | MCC | HCEX |
|---|---|---|
| Model LOD | Forced to super high except one checksum | By pixel size |
| Rendered object cap | 512 | 256 |
| Object names | 640 | 512 |
| `cast shadow by default` tag flag | Re-enables shadows for types that disable them | Absent |
| Scenario "permutation" on placements | Ignored (stub) | `object_add_scenario_permutation` is called (body not read) |
| Static lighting | Retry flag while textures load; `halo_closeup` hack | Neither |
| Child scenarios | Merged at load (tag build) | Cache build |
| Multiplayer fix-ups | Two maps patched in code | Absent |
| Vehicle remapper add condition | A game-engine test (MCC 0x54D360) | `game_connection() == 2` |
| Shadows, detail objects, decals, lens flare submit, device groups, placement walk | Same rules and constants where both were read | |

## 13. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | Do `not placed` bits 1–3 (difficulty) do anything? | Not tested in the three placement functions in either build; no placement function among HCEX callers of `game_difficulty_level_get`. No whole-binary search for other readers of datum +4. 228 kit placements use them |
| 2 | `use player appearance` (bit 4) and `appearance player index` (MCC) | Not read by the functions covered; consumer not looked for |
| 3 | Placed decals in the tag build: 43 of 55 sbsps with runtime decals have zero cluster ranges | No code in MCC tag_test writes cluster +12/+14 or reads scenario decals (operand scans for 0x258 and 0x3A8). Who builds runtime decals (Sapien on save, or the cache builder) was not found: Sapien's readers of scenario +936 that were opened are editor tools. Whether MCC really shows no placed decals on those levels from loose tags is untested |
| 4 | `vectors3d_from_euler_angles3d` convention (yaw, pitch, roll order and signs) | Call seen only |
| 5 | gbxmodel cutoff reversal at load | Inferred from tag values against the run-time tests; loader not read |
| 6 | Readers of the light fixture datum's colour/intensity/falloff/cutoff | None in the device functions read; no scan |
| 7 | `decal_new_from_collision` arithmetic (basis from random angle, clip, wrap walk, vertex packing) | Structure, flags, tables and call order read in MCC; not transcribed. HCEX `decal_clip_to_surface` 0x83740CA8 dumped, not read |
| 8 | Lens flare per-reflection draw maths and the occlusion history filter (fade in/out rate) | Draw skimmed; history update (MCC 0x83AD70) not read. The previewer already draws object flares, so only parity matters |
| 9 | Dead-unit pose: which animation the placement "ping" selects (state 25) | HCEX `unit_place` read; `unit_ping_animation` not |
| 10 | Light tag run-time pad +28…+40 (spot cosines, cone sphere factors) | Used in 2.8 and 6.2; the light postprocess not read |
| 11 | MCC map ids in `game_engine_mcc_map_fixups` | Constants decoded; id-to-map table not read |
| 12 | `scavenger hunt objects`, MCC terminals/skulls | Not traced |
| 13 | Netgame flag consumers (flag weapon creation, hill markers) | Xrefs only |
| 14 | Object flags 0x2000 (machines, units, items) and 0x20000 | Set sites seen; meaning not traced |
| 15 | Specular dynamic light pass; diffuse light gel transform constants | State and shader choice read; constants not transcribed |
| 16 | Sapien: how AI starting locations, netgame flags and decals are drawn in the editor | Only the object sync function and marker tag names read |
| 17 | MCC-only calls inside `object_types_place_all`: 0x59DB10 and 0x59C2B0 (guarded by 0x876270) between the two phases, 0x59DAD0 at the end | Seen in the decompile (players code range); not read. HCEX has no counterpart at those points |
| 18 | Size and eviction of the cached object render state pool; what else a slot holds | Only the lighting fields and frame counters were read |

## 14. Function index (this round)

HCEX addresses are for cross-reference. HCEX bodies were read for placement, lighting, object shadows (render side), detail-object structure code, structure decals, devices, encounters and item spawn; the HCEX rasterizer functions for shadows, detail objects, decals and diffuse lights were located by name only, and those rules come from MCC.

| Function | MCC | HCEX |
|---|---|---|
| `game_initialize_for_new_map` | 0x54CDF0 | 0x83687B78 |
| `objects_place` / `object_types_place_all` | 0x809520 / 0x7FE5D0 | 0x836EE188 / 0x83702EC0 |
| `object_types_place_objects` | inlined | 0x83702C10 |
| `object_new_from_scenario` / `object_new_by_name` | 0x804AE0 / 0x804A60 | 0x836F2248 / 0x836F2CA8 |
| `object_new_with_datum_role_control` | 0x804D80 | 0x836F16C8 |
| `object_choose_random_region_permutations` | 0x8068A0 | not read |
| `unit_place`, `weapon_place`, `equipment_place` | 0x8D7E90, 0x8F4490, 0x8E72F0 | 0x836D2760, 0x836D84D0, 0x837B5DC8 |
| `machine_place`, `control_place`, `light_fixture_place` | 0x51C1C0, 0x51BC60, 0x51C050 | 0x837BBE60, 0x837E9A78, 0x837E99B0 |
| `device_add_scenario_information` | 0x51C6E0 | 0x837B5B60 |
| `scenery_new`, `machine_new`, `item_new`, `sound_scenery_new` | 0x80A790, 0x51C150, 0x8E89A0, 0x887A80 | 0x837E9D60, 0x837BBF30, —, 0x837E9CF8 |
| `vehicle_remapper_init/add_vehicle/process_no_teams` | 0x7FF070, 0x7FEDF0, 0x7FF490 | 0x83700DC8, 0x83700EE8, — |
| `scenario_postprocess`, `scenario_merge_child_scenarios` (descriptive) | 0x872E60, 0x8733D0 | — |
| `game_engine_update_item_spawn`, `match_game_type` | 0x55EFE0, 0x561EE0 | 0x8374CE38, by name |
| `ai_place`, `encounter_create` | 0x4B1430, 0x4CED80 | 0x836E7700, 0x8370DEF8 |
| `object_get_cached_render_lighting`, `object_render_state_refresh` | 0x82F580, 0x82F860 | 0x836E6E98, 0x836E6A68 |
| `lights_prepare_for_object_static/_dynamic` | 0x7FAEE0, 0x7FADA0 | 0x836FA6A0, 0x836F9F78 |
| `lights_distant_lighting_at_point`, `build_distant_lights` | 0x7FA2E0, 0x7F8EF0 | 0x836FA0C8, 0x836F8E88 |
| `structure_test_vector`, `structure_render_surface_from_point_and_leaf` | 0x897E40, 0x897AC0 | 0x837448E8, 0x83744690 |
| `sample_diffuse_texture`, `sample_lightmap`, `bitmap_2d_get_pixel` | 0x7FCB50, 0x7FCD30, 0x4E73A0 | 0x836F7840, 0x836F76A0, 0x836A6410 |
| `find_point_lights_for_object_in_cluster` | 0x7F94E0 | 0x836F8C60 |
| `rasterizer_dx9_set_model_lighting` (descriptive) | 0x8403E0 | — |
| `render_object`, `render_object_list`, `first_person_weapon_draw` | 0x82FDE0, 0x830260, 0x5CA860 | 0x836E6F18, 0x836E66D0, 0x8369EB70 |
| `object_get_level_of_detail_pixels`, `render_frustum_sphere_diameter_in_pixels` | 0x82F700, 0x82AAB0 | 0x836E60B0, 0x8376CE78 |
| `_rasterizer_environment_shadow_begin/_draw/_end`, `_shadow_model_begin/_draw`, `rasterizer_shadow_convolve` | 0x85C8A0, 0x85CC60, 0x85D230, 0x85D2C0, 0x85D370, 0x85D740 | 0x837A37F8, 0x837A3DD0, 0x837A4308, 0x837A3A70, 0x837A3AF8, 0x837A31F0 |
| `structure_render_detail_objects`, `detail_object_build_vertices` | 0x891C10, 0x844470 | 0x83711A30, 0x83712C28 |
| `_rasterizer_detail_objects_begin/_rebuild_vertices/_draw` | 0x843B80, 0x844270, 0x843CF0 | 0x83712F18, 0x837131C0, 0x837133A8 |
| `structure_decals_update`, `decal_new`, `decal_new_from_collision` | 0x894A80, 0x5209D0, 0x520BC0 | 0x837E2E00, 0x83742E78, 0x83741948 |
| `decal_projection_create`, `decal_clip_to_surface`, `decal_sprite_get_bounds`, `decal_insert`, `decals_delete_permanent_from_cluster` | 0x522E70, 0x51F9C0, 0x523320, 0x5206E0, 0x5234E0 | 0x83740878, 0x83740CA8, 0x837401C0, 0x83741420, 0x83741878 |
| `_rasterizer_decals_begin/_draw` | 0x842880, 0x842B50 | 0x83711068, 0x83711270 |
| `rasterizer_lens_flare_submit`, `rasterizer_light_submit`, `lights_queue_lens_flare` | 0x839890, 0x83AC00, 0x7FC160 | not matched |
| `_rasterizer_environment_diffuse_lights_begin` | 0x8484C0 | 0x83788F08 |
