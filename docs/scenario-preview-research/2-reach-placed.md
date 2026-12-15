# Round 2 — Halo: Reach (MCC): what stands in a level

Scope: placed objects and how they are created, lit, shadowed and drawn inside a
level; cubemaps; decorators; decals; lights; ambient things; AI at load. Builds
on `1-reach-level.md` (round 1); nothing there is repeated except where this
round corrects or completes it.

## 0. Sources and marks

| Mark | Meaning |
| --- | --- |
| `[read X:addr]` | decompiled in `haloreach_tag_debug.xex` (Xbox 360 debug, full symbols) |
| `[read M:addr]` | decompiled in `reach_tag_test.exe` (MCC game build, the target) |
| `[read T:addr]` | decompiled in MCC `tool.exe` |
| `[loc M:addr]` | located in MCC by a shared assert/event string, body not read |
| `[tag]` | seen in a kit tag (tag and field named) |
| `[hlsl]` | kit shader source (`hlsl_include` under `tags/shaders`) |
| `[faux]` | `reach-tool_faux/source` |
| `[inferred]` | not read; reasoning given |

- Where both X and M are given the MCC body was read and agrees unless a
  difference is stated. Offsets inside tags are quoted as **MCC** offsets with
  the field name from `definitions/haloreach_mcc`; the 360 build's scenario,
  Lbsp and sbsp layouts differ by a few bytes and are not quoted.
- Placement-datum offsets (`+4 placement flags` …) are identical in both
  builds `[read X:0x82BD5388, M:0x140D321A0]`.
- Hex-Rays fails on four functions (X `structure_bsp_build_decorators_from_scenario`;
  M `light_placement`, `render_object_imposters_begin`, and until redefined
  `render_decorators`, `lights_prepare_for_object_static_new`). Each is read in
  the other build; noted where it matters.
- Levels inspected: `levels\solo\m35`, `levels\solo\m50`,
  `levels\multi\forge_halo`, `levels\multi\20_sword_slayer`.
- 38 functions were named in `reach_tag_test.exe.i64` (appendix B). All three
  databases used are closed.

## 1. Placement → object creation

### 1.1 Which copy of the placements is real (scenario vs `scenario_*_resource`)

**The resource tags win.** At scenario load the game and tool purge the
scenario's inline blocks and reload them from the resource tags.

| Step | Evidence |
| --- | --- |
| `scenario_postprocess(scenario, for_editor)`: when `!for_editor` it calls `scenario_merge_scenario_resources`, `scenario_merge_hs_source`, `scenario_merge_ai_resources` | `[read X:0x82F35288, M:0x1400FFAD0]`, `[faux scenario_definitions.cpp:109-152]` (tool 0x140B3FBD0) |
| Runs only if scenario `scenario resources` has an element and its `new split resources` has an element | `[read X:0x832EC208, M:0x140109B70]` |
| Pass 1, for each of 21 resource types whose reference has a **loaded tag index**: purge that type's blocks from the scenario (block → delete all elements, data → size 0, counter → 0) | `[read X:0x832E7BE8, 0x832E79D0; M:0x140109B70; T:0x140AD8590]` |
| Stale indices into `object names`, `editor folders` and one more block are removed | same |
| Pass 2, per type: `scenario_resource_load` → `scenario_resource_merge(scenario, resource tag, field table)`, then the reference index is set to NONE | `[read X:0x832E8F38, 0x832E8308; M:0x14010A7F0; loc T:0x140AD9210]` |
| A reference that names a tag which did not load: event "missing scenario resource '%s'", the type's inline blocks are **kept** (purge is skipped for it) | `[read X:0x832E8F38, M:0x14010A7F0]` |

`scenario_resource_merge` per field kind `[read X:0x832E8308]`:

| Kind | Action |
| --- | --- |
| 0, 1 (blocks, palettes) | `tag_block_delete_all_elements(dest)` then deep copy of the resource block (designer-zone palettes are remapped first) |
| 2 (data) | copy |
| 3 | append |
| 5 (names) | add the resource elements not already present (compare proc) |
| 6 | overwrite matching elements |
| 7 | copy one 4-byte counter (object id salts) |

The 21 types, in order `[read M: table 0x141E1E7D0]`: scenery, bipeds,
vehicles, equipment, weapons, lights, devices, effect_scenery, decals,
cinematics, trigger_volumes, cluster data, sound_scenery, comment flags,
creatures, structure lighting, decorators, sky_references, cubemap info,
thespian, dumplings — one reference each in
`scenario resources[0]/new split resources[0]` (16 bytes apart, same order)
`[tag m35, forge_halo: all 21 set]`. Crates live in the scenery resource,
machines/terminals/controls/device groups in the devices resource `[tag]`.

- The per-type field tables are filled by static initialisers and were not
  dumped (open question 1); which exact scenario blocks each type owns is from
  the resource tags' own block lists `[tag]`.
- Editor path: Sapien/Guerilla use `scenario_load_scenario_resources_for_editing`
  `[read X:0x832E7800 name, callers]`, so the split is also an editing
  convenience, but **every non-editor load merges**.
- Previewer rule: for each type, if the resource tag exists use its blocks,
  else the scenario's inline blocks. In m35 the two agree (scenery 122, crates
  234, machines 19, decals 677, cubemaps 121 …) `[tag]`.

### 1.2 Structure BSP `environment objects`

Not created from the sbsp. They are **synchronised into the scenario's own
placement blocks** and then created like any placement.

- `structure_bsp_connect_to_scenario_resources_unlocked(scenario, bsp index,
  sbsp)` → `scenario_synchronize_structure_objects` →
  `c_structure_object_synchronizer` `[read X:0x82FEC0A8, 0x82F376F0,
  0x82F37738; loc M:0x140102B20; loc T:0x140B42AA0]`. Called for each newly
  active BSP from `scenario_postprocess_new_bsps_after_zone_switch`
  `[read X:0x82D1ADB0]`.
- Per object type: `update_object_palette` (find or insert the palette entry),
  `update_existing_objects`, `add_structure_objects`; then duplicates of one
  structure object arriving from two BSPs are merged ("merging structure
  object %d:%s from bsps %d and %d").
- A synchronised placement has `object id/source` = `structure` (0) and
  `object id/unique id` = the environment object's `unique id`.
- `synchronize_object` `[read X:0x82F38918]` re-copies from the sbsp
  `environment objects[]` element when the placement flag allows:

| Placement flag | Copied from the environment object |
| --- | --- |
| 5 `lock transform to env. object` | `translation` → position, `rotation` (quaternion → Euler), `scale` |
| 4 `lock type to env. object` | `palette_index` (through the remap built by `update_object_palette`) |
| 7 `lock name to env. object` | `scenario object name` (adds an object name; clears it on a clash) |
| (new object only) | `variant name`; active change colours cleared |

- Kit scenarios already contain these placements (m35 `scenery[3]` has source
  0, origin bsp 5, flags 0xB0 = bits 4, 5, 7) `[tag]`. A previewer that reads
  the scenario placements must **not** also instantiate sbsp
  `environment objects`; to match the game exactly it re-applies the three
  locks above from the sbsp.

### 1.3 Load sequence

| Order | Function | What |
| --- | --- | --- |
| 1 | `game_create_objects` `[read X:0x82F13CC8]` | `object_placement_create_global_objects(game mode, false)` then `lights_place(game mode)` |
| 2 | per BSP activation: `object_placement_initialize_for_new_structure_bsp(mask)` `[read X:0x82BD4AE0, M:0x140D32D00]` | `object_placement_initialize_pvs_bound_objects(mask)` (game only), then `object_placement_create_active_zone_set_objects(1)`; mode 2 (skies only) when a cinematic suppresses BSP object creation |
| 3 | same call, first thing | `object_placement_create_active_zone_set_skies`: one sky object per scenario `skies[]` whose `active on bsps` intersects the active BSP mask `[read X:0x82BD7ED0, M:0x140D31560]` |
| 4 | `game_create_ai` → `ai_place` | §9 |
| 5 | multiplayer: `game_engine_initialize_for_new_round` → `c_map_variant::create_all_objects` | §1.7 |

Both creation loops walk **object types 0..13 in enum order** and, within a
type, the placement block in index order `[read X:0x82BD76A0, 0x82BD78D0;
M:0x140D31560]`:

`biped, vehicle, weapon, equipment, terminal, projectile, scenery, machine,
control, sound_scenery, crate, creature, giant, effect_scenery`

- A type is skipped when its object-type definition has no scenario datum or
  palette offset (projectile `[inferred: no scenario block]`).
- After each loop `scenario_objects_synchronize_parent_placement` attaches
  created children to their parents.

### 1.4 Which placements are created

| Test, in order | Global pass (step 1) | Zone-set pass (step 2) |
| --- | --- | --- |
| Already has an object with this scenario datum index | — | skip |
| `pvs bound` (bit 10) | never global | skip (handled by the PVS pass) |
| "placed globally" = `startup` (11) set **and** `not automatically` (0) clear | required | skip |
| `can attach to bsp flags` & active BSP mask ≠ 0 | — | required. For an object with persistent state on a zone switch the mask is only the BSPs not active before |
| `not automatically` (0) | (excluded above) | skip |
| Multiplayer with a running engine: `c_map_variant::can_place_scenario_object(type, index)` | required | required |
| `object_new_from_scenario_internal`: named object already exists | skip | skip |
| `never placed` (6), palette index out of range, or palette tag NONE | skip | skip |
| `object_placement_allowed_by_game_engine` (§1.7) | required | required |

`[read X:0x82BD9860, 0x82BD9108, 0x82B658B0, 0x82BD5388; M:0x140D34D90,
0x140D31560, 0x140D321A0]`

- No difficulty test and no designer-zone test appears in these functions
  (checked: every branch of the five functions above). Designer zones act
  through `object_placement_prepare_for_non_bsp_zone_set_switch`
  `[X:0x82BD5090, name only]` — not read (open question 2).
- `pvs bound` objects are created temporarily at BSP load, their clusters
  recorded in sbsp cluster blocks, then deleted; they are re-created by PVS
  activation `[read X:0x82BDB2F0]`.

### 1.5 BSP policy

`get_runtime_object_placement_policy` `[read X:0x82BD99B0, M:0x140D30CA0]`:

| `bsp policy` | Runtime policy | Manual BSP flags used |
| --- | --- | --- |
| 1 `always placed` | 0 | none |
| 2 `manual bsp placement` | 2 | `manual bsp flags` |
| 0 `default`, type in {biped, vehicle, weapon, equipment, crate, creature, giant} (mask 0x1C0F) | 0 | none |
| 0 `default`, any other type | 1 | `1 << object id/origin bsp index` |

`can attach to bsp flags` is a **stored** field, rebuilt by
`scenario_object_update_can_place_flags*` `[read X:0x82BD7F70, 0x82BD8080]`:

- no parent: manual flags; and when policy ≠ 2 also the old value and every
  BSP whose structure contains the object's starting bounding sphere
  (`calculate_object_creation_bsp_attachment`);
- with a parent: the ultimate parent's flags (or the sky's `active on bsps`)
  OR'd with its own manual flags.

**The stored value is not enough.** It is filled for manual-policy and
structure-sourced placements (m35 `scenery[3]`: 0x1FFF) but is **0 on most
default-policy mobile placements**: m35 crates 224 of 234, equipment 24 of 24,
weapons 12 of 13, vehicles 12 of 14, bipeds 6 of 6; 20_sword_slayer sound
scenery 304 of 359 `[tag]`. With 0 the zone-set test of §1.4 would never pass,
so the game must recompute it when BSPs load — `scenario_placement_update_bsp_attachment`
`[X:0x82BD8250, name; callers not read]` `[inferred]`. The previewer computes
it by the rule above: for policy ≠ 2, OR in every loaded BSP whose structure
contains the object's starting bounding sphere
(`object_placement_find_initial_location_bsp_mask` `[X:0x82BDA030, not
read]`); in practice "the BSPs the placement position lies in".

### 1.6 The placement datum

`object_placement_data_new_from_scenario_object(type, index, placement,
palette, is_editor, out)` `[read X:0x82BD5388, M:0x140D321A0]`.

| Field (offset) | Use |
| --- | --- |
| `type` (+0) | palette index → object tag; remapped by the game variant's vehicle/weapon set for vehicles and weapons |
| `name` (+2) | object name; the object is not created twice under one name |
| `object data/placement flags` (+4) | bits 0, 6, 8, 10, 11 as above; 8 `create at rest` → placement flag 3 (forced on for biped, vehicle, weapon, equipment, terminal, scenery, machine, crate, creature, giant when the caller asks, mask 0x1CDF) |
| `position` (+8) | world position; **replaced by the parent's world position** when a parent object exists |
| `rotation` (+20) | Euler angles → forward/up (`vectors3d_from_euler_angles3d`) |
| `scale` (+32) | ≤ 0 means 1.0 |
| `bsp policy` (+51), `manual bsp flags` (+52) | §1.5 |
| `light airprobe name` (+56) | §2.2 |
| `object id` (+60): `unique id`, `origin bsp index`, `type`, `source` | identity; matches lightmap probes (§2.2) |
| `editor folder` (+68) | editor only |
| `parent id/parent object` (+74) | object name index; if that object exists and is not itself: parent index, `parent marker` (+76), `connection marker` (+80) |
| `can attach to bsp flags` (+84) | §1.5 |
| `permutation data` (+88): `variant name`, `active change colors` (+92), four `rgb_color`s (+96) | copied only for biped, vehicle, weapon, terminal, scenery, machine, control, crate, giant (mask 0x15D7) and only when the datum is ≥ 112 bytes |
| `multiplayer data` (88 bytes) | copied whole; `megalo label` resolved against the map variant in custom games |

Per-type `*_place` procs (`object_type_place` runs every proc in the type's
inheritance chain) `[read X]`:

| Type | Function | Reads |
| --- | --- | --- |
| scenery | `scenery_place` 0x82CA9858 | permutation; `Pathfinding policy` → object flags 21/22; starts the idle animation. `Lightmapping policy` is not read here |
| crate | `crate_place` 0x82CA9190 | pathfinding policy |
| machine | `machine_place` 0x82C83388 | `machine data/flags` bits 0–7 → machine flags; pathfinding policy |
| control | `control_place` 0x82CA78C0 | `control data/flags` bit 0, `device data/flags` bits 1–2 … |
| device (machine, control, terminal) | `device_place` 0x82C32690 | §11 |
| vehicle | `vehicle_place` 0x82C1D408 | `unit_place`; permutation |
| biped | `biped_place` 0x82C01F70 | `unit_place`; permutation |
| unit | `unit_place` 0x82B994E8 | body vitality (> 0 sets it); flag 0 = placed dead (killed silently, weapons and equipment deleted); flag 2 → unit flag 10 |
| weapon | `weapon_place` 0x82B15C10 | initial rounds; flag 0 `initially at rest` (else z += 0.05); flag 2 `does accelerate` |
| equipment | `equipment_place` 0x82BFC858 | flag 2 `does accelerate` |
| giant | `giant_place` 0x82C94E18 | `unit_place`; permutation; foot tracking |
| sound scenery | `sound_scenery_place` 0x8322BE50 | volume type, height, distance and cone overrides |
| terminal, effect scenery | — | `device_terminal_place` / `effect_scenery_place` are symbols without a function body in the database |

### 1.7 Multiplayer and Forge

What stands on a multiplayer map is decided by the **runtime map variant**.

- `game_engine_initialize_for_new_map` `[read X:0x82F1DEB0]`: if the game
  options' map variant `is_built_from_scenario` → `rebuild_from_scenario`,
  else `rebuild_from(saved variant)`.
- `c_map_variant::rebuild_from_scenario` `[read X:0x830F7720, 0x830F8B38;
  loc M:0x14021C4F0]`: for the seven **collected types** — vehicle, weapon,
  equipment, scenery, machine, control, crate (mask 0x5CE) — every scenario
  placement whose object tag has `multiplayer object` properties **and**
  appears in a scenario `map variant palettes` entry is copied into a variant
  slot (651 slots, 256 quotas).
- `c_map_variant::can_place_scenario_object(type, index)` `[read X:0x830FABA0,
  M:0x1402151A0]`: false for a collected type whose object tag is in the
  variant's palette. So those placements are **not** created by §1.4; the
  variant creates them.
- `c_map_variant::create_all_objects` `[read X:0x830FB5A0, 0x830FB488,
  0x830FB8E0]`: each occupied slot with no parent slot → placement data from
  the slot (palette entry's object tag and variant name, position, forward,
  up) → `object_placement_allowed_by_game_engine` → `object_new`. A slot with a
  parent slot is positioned relative to it
  (`get_variant_object_spawn_location` `[read X:0x830F9D18]`).
- `rebuild_from(saved)` copies the saved slots and does **not** register the
  scenario's placements `[read X:0x830F5FC0]`: a saved variant is
  self-contained.

`object_placement_allowed_by_game_engine` `[read X:0x82BD5B98]` (only when a
game variant exists):

| `multiplayer data` field | Rule |
| --- | --- |
| `game engine symmetric placement` | 0 ignore; 1 only in symmetric games; 2 only in asymmetric games (skipped in Forge) |
| `game engine flags` | if not empty, the running engine's bit must be set |
| `spawn flags` bit 2 `hide unless megalo required` | asks the engine (vtable call) |
| `spawn flags` bit 3 `is shortcut object` | only when shortcuts are allowed |
| object tag `multiplayer object[0]/type` | grenade (2), powerup (4), equipment (5), turret (10) gated by the game options |

`spawn flags` bit 1 `not initially placed` does not gate creation here; it is
copied to a multiplayer-object flag for the engine
`[read X:0x82C737E0]` (megalo handling not traced).

What a static preview needs:

| Map | Source of the objects players see |
| --- | --- |
| Shipped map, default variant (e.g. `20_sword_slayer`) | the scenario's placements (scenery 245, crates 98, weapons 23, vehicles 4, equipment 8 `[tag]`), filtered by `game engine flags` / symmetry for the mode chosen. Identical positions whether created by §1.4 or by the variant |
| `forge_halo` under tag_test (no saved variant) | scenario only: 19 scenery, 19 sound scenery, 30 effect scenery, **0** vehicles/weapons/crates `[tag]`. The 16 `map variant palettes` (135 crate, 21 weapon, 11 vehicle palette entries) are the Forge menu, not placements |
| Forge World maps players know (Hemorrhage, Asylum …) and any Forge edit | a saved map variant (`.mvar`). **None is in the kit** (searched `~/Halo` to depth 6 for `*.mvar`: 0 files). The previewer would need an mvar reader: slot → quota → scenario `map variant palettes` entry → object tag + variant, position, axes, parent slot |

## 2. Object lighting in a level

### 2.1 Overview

Every object carries one lighting sample: a dual vMF probe, one analytical
light, a bounce light, a shadow direction and a pair of cubemap references.

- Computed for the **ultimate parent** and copied to every child
  (`object_update_cached_render_lighting` `[read X:0x827504C0]`). A held
  weapon, a rider or an attached crate uses its root's sample.
  First person `[inferred from the same copy]`: the player unit's sample.
- Sky objects take the sky render_model's `default dual vmf` and `sun`
  directly `[read X:0x827512E0]`.
- There is **no per-vertex or per-pixel lightmapping of objects at run time**:
  the Lbsp holds only single probes for objects (`scenery probes`,
  `device machine probes`, `airprobes`). Scenery `Lightmapping policy` is not
  read by the functions below (open question 3).

### 2.2 Stored probes: who gets one

`sample_object_lighting_from_probes(object)`, called from `object_new` and at
BSP load `[read X:0x82B42198; loc M:0x140D4B280]`. Needs scenario
`new lightmaps` and a scenario placement.

| Order | Condition | Result |
| --- | --- | --- |
| 1 | placement `light airprobe name` set and equal to global string id 383 | airprobe ref = (object BSP, 0xFFFA): "blend the nearest airprobes" |
| 2 | placement `light airprobe name` set otherwise | nearest (to the placement position) Lbsp `airprobes[]` with that `airprobe name`, over all BSPs → (bsp, index); if none, the scenario `airprobes[]` entry of that name → (0xFE, index) |
| 3 | no airprobe ref, object is **scenery** | the Lbsp (of the object's BSP) `scenery probes[]` element whose `object id` equals the object's → stock probe ref |
| 4 | no airprobe ref, object is a **machine** | same against `device machine probes[]` |
| — | everything else (crates, bipeds, vehicles, weapons, equipment, controls, terminals, effect/sound scenery) | no stored probe |

Named airprobes are rare: 1 of 2531 placements in the four levels
(`hill_intro_airprobe`) `[tag]`. String id 383 was not resolved to text (open
question 4).

### 2.3 Building the sample

`lights_prepare_for_object_static_new(object, force, out sample, …)`
`[read X:0x82BD0740, M:0x140E589E0]`. First match wins:

| # | Condition | Source |
| --- | --- | --- |
| 1 | model flag 2 `model use sky lighting` | sky (row 8) only |
| 2 | airprobe ref valid, and the object has not moved since placement (or model flag 5 `locked precomputed probes`) | ref 0xFFFA → nearest-airprobe blend (row 6); else that one airprobe (`sample_one_air_probe` `[read X:0x82F47DB0]`) |
| 3 | model flag 4 `model use airprobe lighting first` | nearest-airprobe blend |
| 4 | scenery with a stock probe ref whose `object id` still matches | `scenery probes[i]/vmf terms` + `analytical light index` |
| 5 | machine with a stock probe ref, `probes` not empty | `device machine probes[i]/probes[0]` (`vmf terms`, `analytical light index`); only element 0 is ever used, in both builds |
| 6 | otherwise | ray sample of the structure lightmap (§2.4); on failure the nearest-airprobe blend; then sky |
| 7 | nearest-airprobe blend (`c_geometry_sampler::sample_air_probes` `[read X:0x82F48480; loc M:0x1406BAEA0]`) | over Lbsp `airprobes` of the active BSPs: up to the 6 nearest, weight 1/d³ (d ≥ 0.01) normalised; the 16 vMF terms are blended, the two direction triples renormalised; analytical light from the heaviest probe |
| 8 | sky (`lights_sky_lighting_at_point_new` `[read X:0x82BD23D8]`) | sky index for the point's cluster (round 1 §4) → sky render_model `default dual vmf` + `sun`; analytical index `0xFFBEEF00 | sky`. No sky: the first visible sky object's probe |

- "Moved" (`state+5`) is set once the object is more than a threshold from
  its last sample point after 10 frames, unless model flag 5 is set
  `[read X:0x827512E0]`.
- Rows 4–5 also read the wetness byte for that probe from
  `scenario_wetness_bsp_data`.
- MCC object-definition flag bits used `[read M:0x140E589E0]`: bit 1 `search
  cardinal direction lightmaps on failure`, bit 9 `object is always on the
  ceiling`, bit 10 `sample enviroment lighting only ignore object lighting`.
  The 360 build tests bits 1, 12, 13 of a 19-flag enum for the same things;
  **MCC numbering is the one above**.
- 360 only: definition flag 8 fills sbsp `object fake lightprobes` at BSP load
  `[read X:0x82B6A588]`. MCC has no such flag and its assert string is absent
  from the binary (string search). Ignore.

### 2.4 Ray sampling of the structure lightmap

`lights_distant_lighting_at_point_new` `[read X:0x82BD1760; loc M:0x140E57DF0]`
casts test vectors and takes the lightmap sample of the first structure
surface hit (`c_geometry_sampler::sample` `[read X:0x82F49A08]`).
`r = max(bounding radius, 0.05)`, `R = max(r, 0.4)`.

| Case | Rays (origin offset from the object origin → vector) |
| --- | --- |
| cardinal flag (object data flag 12, or definition bit 1) | 9 fixed directions × r |
| definition bit 9 (ceiling) | 1 ray: from down·0.1r, up·3R |
| flying (vehicle type in mask 0x2924, flying creature, biped movement type 2) | down·2R; up·2R |
| dead biped | world down·10R from up·r; −object-up·3R; −object-up·4R from object-up·r |
| scenery or biped | −object-up·3R; −object-up·4R from object-up·r; world down·10R from world up·r |
| everything else | world down·10R from world up·r (a vehicle with r > 2 in a scenario flagged `big vehicle use center point for light sampling`: from up·0.1r) |

At a hit `[read X:0x82F49A08]`:

| Surface | Sample |
| --- | --- |
| cluster / per-pixel instance | per-pixel lightmap at the hit's lightmap UV (`sample_lightprobe_textures`), analytical light = the instance's or BSP's index |
| per-vertex cluster or instance, probe instance | interpolated per-vertex data / the instance probe |
| another object | that object's cached lighting |
| BSP with no valid lightmap (or Lbsp flag 0x80) | sky default probe + 0th sky light (outcome 4/6) |
| scenario without `new lightmaps` | `c_geometry_sampler::m_default_lightprobe_sample` (outcome 1) |

So an object in a level with **no lightmap data** gets the sky's
`default dual vmf` and sun, or the built-in default probe when there is no
sky either.

### 2.5 The sample and its update

`s_geometry_sample` (212 bytes) `[read X:0x82F48350, 0x82F48480]`:

| Offset | Content |
| --- | --- |
| 0 | position |
| 12 | dual vMF, 16 floats = `vmf terms[16]`: dir0.xyz, mask; colour0.rgb, bandwidth; dir1.xyz, mask; colour1.rgb, w. Both masks are equal (assert) |
| 76 | analytical light as stored (direction or position, colour, is-directional, index) |
| 108 | the same light made directional at the object's position |
| 140 | bounce light |
| 172 | ground colour (0.5 for probes, 0 for airprobes) and up vector |
| 204 | wetness |

After sampling: if the vMF mask ≤ 0 the analytical light is cleared; a point
light is converted to a directional one aimed from the object.

Refresh `object_refresh_lighting(state, object, camera distance)`
`[read X:0x827512E0, M:0x140827220 (constants checked)]`:

| Quantity | Rule |
| --- | --- |
| first sample, or object not drawn last frame | snap to the new sample |
| re-sample trigger | moved more than `max(0.05, r·max(0.05, 0.2/n))` (n = frames since last sample) **and** n > 10; forced snap after 7 unseen frames |
| suppression | not re-sampled if speed < 0.01 and object data flag 20 clear |
| throttle | at most every `max(2·windows + 1, ⌊2·distance⌋)` frames within 30 wu; `20·windows + 40` beyond |
| interpolation step | `t = min(1, 0.5 · max(0.2x, 0.1/x) · game speed)`, `x = clamp(speed / r, 0.1, 5)` |
| `interpoloate_lightmap_sample` `[read X:0x827521F0; loc M:0x140826930]` | done when the summed difference ≤ 0.05; else vMF lerp by `0.3·t'`, lights by `t'`, masks by `t`, `t' = clamp(t · exp(clamp(k/√(ln err − ln 0.05), 0, 1)), 0, 1)` |
| cubemap blend | `+0.5·t` per update; shadow direction lerp `0.1·t` |

A static preview needs only the converged sample.

### 2.6 Constants an object draw receives

`c_object_renderer::setup_per_object_render_state` →
`c_lighting_interface::setup_object_lighting_for_pass(render_lighting, …, pass)`
`[read X:0x82742878, 0x826DD650; M:0x140885320, 0x14087E910]`, for passes 2
(static lighting) and 6 (single pass):

1. Light L = the sample's directional analytical light; if its index names an
   animated uber light (an `stli` light with a `user control`), L's colour is
   that light's current colour `[read X:0x826DE090]`.
2. `t = construct_analytical_light_from_dualvmf(sample, L)`
   `[read X:0x827402C8, M:0x140828CD0]`:

```
m  = vmf mask (terms[3])
S0 = sum(colour0.rgb) ; S1 = sum(colour1.rgb) ; S = max(S0 + S1, 1e-5)
A  = sum(L.colour) * m
t  = (S + A <= 1e-4) ? m : min(A / (S + A), m)
vmf_dir    = normalize(dir0 * S0/S + dir1 * S1/S)
vmf_colour = colour0 * S0/S + colour1 * S1/S
L.direction = normalize(vmf_dir * (1 - t) + L.direction * t)
L.colour    = vmf_colour * (1 - t) + L.colour * t
```

3. Submitted:

| Constant | 360 | MCC | Value |
| --- | --- | --- | --- |
| lighting constants 0–3 | PS c1–4, VS c240–243 | cbuffers 0x55 / 0x50, registers 0–3 | the sample's 16 terms with **terms[3] = 1.0** and **terms[11] = t**; PS bool 122 = false |
| analytical light | PS c12–13, VS c244–245 | 0x56 reg 0–1, 0x52 reg 2–3 | L.direction, L.colour (directional) |
| bounce light | PS c58–59 | not mapped | the sample's bounce light |
| cubemaps | samplers 16, 17; PS c15 | texture slots 20, 21; id 0x570001 | §4 |

   The shader's cloud gel term (`vmf[0].a·(1 − vmf[2].a + cloud·vmf[2].a)`,
   round 1 §3.6) therefore dims only the true-sun fraction `t`.
4. Shadow direction `[read X:0x827401A8]`:
   `−normalize(L_dir·m·brightness(L) + dir0·brightness(colour0) +
   dir1·brightness(colour1))`, down if degenerate.

So an object always has a key light for specular, even in shade: the vMF
lobes' weighted mean stands in for the analytical light. The previewer's
current "default probe + one analytical light" stand-in maps directly onto
this; only the inputs change.

### 2.7 Entry point and PRT

- Objects reach `render_mesh_part` with no lightmap attributes
  `[read X:0x82744CB0, 0x82742108 call sites]`, so round 1 §2.4's "no
  lightmap" rows apply `[inferred for the selection itself: the object call's
  arguments to `select_mesh_entry_point_for_pass` were not traced]`: mesh
  `lighting policy` 0 → `vertex color lighting`, 1 → `static_sh` /
  `single_pass_single_probe`, 2 → `static_prt_ambient` /
  `single_pass_single_probe_ambient` (falls back to the SH entries when PRT is
  disabled by the performance throttle flag).
- Whether an object draws two-pass or single-pass (`e_object_entry_point_flags`)
  was not read (open question 5).

## 3. Shadows

Object shadows are per-object shadow maps applied to the screen-space shadow
mask (round 1 stage 7). There is no cascade.

| Topic | Rule | Evidence |
| --- | --- | --- |
| Who casts | root objects only. Never if object data flag 15. In a cinematic: only objects with data flag 20. Else never if definition flag 0 `does not cast shadow`; then by `lightmap shadow mode`: `default` → bipeds and vehicles only; `never` → no; `always`, `blur` → yes unless equipment, projectile or sound scenery | `[read X:0x827501C0]` |
| Fade | shadow alpha = `fade2(d, shadow fade distance, 0.15, 2.0, shadow_fade_distance_scale)` × `(1 − saturate(5·k))`; drawn when the byte > 10 | `[read X:0x83070C08, 0x82735130]` |
| Direction | the object's shadow direction (§2.6 step 4), down as fallback | `[read X:0x827347F0]` |
| Volume | from the bounding sphere: starts `r` behind the centre along the direction, width `2 · shadow radius` | same |
| Resolution | `sphere diameter in pixels × throttle shadow quality lod` picks among the shadow surfaces (800², 512², 256², 128²; MCC adds 1600² `shadow_hq`) | `[read X:0x82738A38]`, round 1 §1.1 |
| Bias | model `shadow depth compare bias` / `shadow slope scale bias` (and the dynamic-light pair) override the globals when slope ≠ 0 | `[read X:0x82735130]` |
| Blur path | `try_to_render_blurry_shadow(fade, resolution)` first, else generate + apply | same, not read further |
| Lands on | everything that reads the mask: `vmf[0].w *= mask.a; vmf[1].rgb *= mask.r` in structure and object static-lighting shaders; single-pass results get the full-screen apply (round 1 stages 7–8) | round 1 `[hlsl]` |
| Count cap | throttle `max shadow casting objects` (0 = off) | `[tag performance_throttles]`, `[inferred use]` |
| MCC `high_quality_shadows` | selects the dynamic-light hq entry points (round 1 §1.3); its effect on this object-shadow pass was not traced | open question 6 |
| Dynamic-light shadows | `c_lights_view::render_cpu_light_with_shadow` / `render_light_shadow` (names); not read | open question 6 |

## 4. Cubemaps (carry-over)

### 4.1 Who fills `cluster cubemaps` and `cubemap sample 0`

**The engine, when a BSP is connected to its scenario** — in the game for tag
builds and in tool for cache builds. Loose sbsps are empty because nothing has
run yet.

- `structure_bsp_connect_to_scenario_resources_locked(scenario, bsp index,
  sbsp)` calls `structure_bsp_build_cubemaps_from_scenario` and
  `structure_bsp_build_instance_cubemap_references`, unconditionally
  `[read X:0x82FECAC8; M:0x140128A20; T:0x140B13110]`.

`structure_bsp_build_cubemaps_from_scenario` `[read X:0x8306E3B0; loc
M:0x140356DF0; loc T:0x140E62B10]`:

1. Bitmap = scenario `structure bsps[bsp]/cubemap bitmap group reference`.
   Clear every cluster's `cluster cubemaps`. Stop if the scenario has no
   `cubemaps` or the bitmap is missing.
2. For each scenario `cubemaps[j]` whose `manual bsp flags` is 0 or includes
   this BSP:
   - checksum = `fast_checksum_3(0x6212010, int(x·10), int(y·10), int(z·10))`
     of `cubemap position`, split into two shorts
     `[read X:0x8306E2E0]`;
   - the cubemap's image is the bitmap `bitmaps[k]` whose
     **`registration point`** equals that pair. No match → cubemap skipped;
   - points = `cubemap position` + each `reference points[]` position. For
     each point: BSP leaf → cluster. The first point in a cluster adds a
     `cluster cubemaps` element {`scenario cubemap index` = j, `cubemap
     bitmap index` = k} with one reference point; later points in the same
     cluster add reference points to it.
3. Every cluster left with none gets one element: the cubemap (among those
   matched) with the point nearest the cluster bounds' centre.

`structure_bsp_build_instance_cubemap_references` `[read X:0x82FEB680; M:
inlined in 0x140128A20]`: per instance, cluster = cluster at `world bounding
sphere center` (else the cluster that lists the instance); `cubemap sample 0`
= the nearest reference point in that cluster's `cluster cubemaps`: {cluster
reference, cluster-cubemap index, reference point index, bitmap index}.

### 4.2 How a draw picks and blends

`c_dynamic_cubemap_sample` (20 bytes: current {cluster ref, cluster-cubemap
index, reference point, bitmap index}, previous {same}, blend)
`[read X:0x82762A78, 0x82762EA8, 0x82763000]`:

- Search (objects: on each lighting re-sample, §2.5; only when blend ≥ 1):
  cluster at the object's origin → nearest reference point over all that
  cluster's `cluster cubemaps`. Within the same cluster it switches only if
  `new_d² < (1 − 0.1)² · current_d²`. On a switch previous = current, blend =
  0; with no valid previous, blend = 1.
- Blend rises by `0.5·t` per update (§2.5) to 1.

Submission `render_method_submit_dynamic_cubemap(slot, bitmap index, bsp)`
`[read X:0x826D6210, M:0x140817F70]` — MCC agrees with round 1's 360 reading:

| Item | Value |
| --- | --- |
| slots | 360 samplers 16 (current), 17 (previous); MCC texture slots 20, 21 |
| image | `structure bsps[bsp]/cubemap bitmap group reference` → `bitmaps[index]`, `type` must be cube map |
| LOD bias | `0.25 · (four times log2 size) − 6`, per slot (`dynamic_environment_blend.x/.y`) |
| blend | `dynamic_environment_blend.w` = blend (360 PS c15; MCC id 0x570001) |
| missing | rasterizer-globals default texture 2, bias 0 |

Shader `[hlsl templated/environment_mapping]`:
`reflection = r0.rgb²·r0.a·blend.w + r1.rgb²·r1.a·(1 − blend.w)`.

| Drawn thing | Cubemap used |
| --- | --- |
| object | its own sample (searched at the root object's origin) |
| structure cluster part | `cluster cubemaps[0]/cubemap bitmap index`, blend 1 (round 1) |
| structure instance | `cubemap sample 0` bitmap index, blend 1 (round 1) |
| object imposters | one sample **at the camera**, re-searched when the camera moves > 0.1 wu, blend += 0.5·distance moved `[read X:0x8278CFC0, 0x8278C878]` |

Kit `[tag]`: scenario `cubemaps` 121 (m35), 146 (m50), 25 (forge_halo), 59
(20_sword_slayer); the per-BSP `*_cubemaps.bitmap` tags exist. The previewer
runs §4.1 itself.

## 5. Decorators in a level

### 5.1 Source and build

Drawn placements come from scenario `decorators[0]/sets[]/placements[]`
(80 bytes each). The sbsp runtime blocks are **built by the engine at BSP
connect** — game (tag build) and tool (cache build):

- `structure_bsp_build_decorators_from_scenario(sbsp, bsp index, scenario)`
  `[read M:0x140125FD0; loc X:0x82FECD90 (no decompile); loc T:0x140B106C0]`,
  from `structure_bsp_connect_to_scenario_resources_locked`. The 360 build
  skips it in the editor and on runtime platform 1; MCC tag_test and tool call
  it unconditionally `[read X:0x82FECAC8, M:0x140128A20, T:0x140B13110]`.
- Scenario postprocess first resets every placement's runtime `bsp index` /
  `cluster index` to NONE `[faux scenario_definitions.cpp:157-170]`.

Per set (skipped with an event if the `decorator_set` or its base render model
is missing):

| Step | Rule |
| --- | --- |
| type check | `type index` < set `decorator types` count, and the type's mesh instance exists in the render model |
| adjust | `s_decorator_placement::adjust` with the scenario's `global offset/x/y/z` |
| cluster | BSP leaf at the position; on failure four retries along the placement's rotated up axis at 0.05, 0.10, 0.15, 0.20; still none → dropped |
| ownership | a placement already claimed by another active BSP is skipped ("duplicated in [BSP, cluster]") |
| block size | `s = clamp(set cull block size, 0.5, 100)` |
| grid | per cluster and set, over the placements' bounding box: `nx = clamp(ceil(extent_x / s), 1, N)`; per x column `ny` likewise over that column's y range; per (x, y) cell `nz` likewise. `N` = 10, or 31 with set render flag 3 `more strictly respect block size` |
| block | one `decorator_runtime_cluster_block` per non-empty cell: `decorator placement count`, `decorator set index`, `decorator instance buffer index/offset`, `position bounds min`, `position bounds size` (each ≥ 1e-4), `bounding sphere center/radius` |
| instance buffer | one vertex buffer per set, vertex type 20, 16 bytes per placement |
| palette | sbsp `runtime decorator sets[]` gets the set reference |

Packed instance (16 bytes, MCC little-endian)
`[read M:0x140125FD0; X:0x82797D00]`, `[hlsl decorators/decorators]`:

| Bytes | Content |
| --- | --- |
| 0–3 | position, UHenD3N (11/11/10 unsigned normalised) → `bounds min + bounds size · p` |
| 4 | sun visibility 0–255 (written by the lighting step) |
| 5 | not seen written |
| 6 | `motion scale` |
| 7 | the type's mesh index |
| 8–11 | rotation quaternion, 4 × 8 bit, components clamped to ±2 (scale rides in the quaternion's length) |
| 12–15 | before lighting: `tint color` rgb (saturated ×255) and `ground tint`; after lighting: baked light RGBE (below) |

### 5.2 Baked light

Lit **at BSP load by the game**, in place, once per cluster (cluster flag
0x10 marks it done): `s_decorator_lightmap_sampler::initialize_for_new_structure_bsp`
→ `structure_bsp_light_decorators_from_scenario` → `light_placement`
`[read M:0x1407FA8D0, 0x1407FC790; X:0x82797D00; loc T:0x141151440]`. A
placement that cannot be lit is removed from its block.

`light_placement` `[read X:0x82797D00; M body not decompiled]`:

1. `tint` = bytes 12–14 / 255, de-gamma'd; `g` = byte 15 / 255 (ground tint).
2. With a lightmap: 10 sample rays from a fixed pattern (start point in model
   bounds, direction, length; two tables, chosen by set `light sampling
   pattern`), transformed by the instance. Set render flag 1 `dont sample
   light through geometry` first tests a ray to the instance centre. Each hit
   gives a lightmap sample → order-3 SH per channel, the surface's ground
   colour and normal, and the sun mask if the analytical light is the sky sun.
   Weight `w = 1 / (distance(hit, instance) + max(0.3·radius, 1e-4))`.
3. No hit: the BSP default sky's vMF constants, normal = up.
4. `light.rgb = max(0, SH(mean normal)) / Σw` (per channel);
   `ground = Σ(w·ground colour) / Σw`; `sun = Σ(w·mask) / Σw`.
5. Without a lightmap: light = the sky probe's bright colour, ground = 0.3.
6. `tint' = tint·(1 − g) + ground·g`; `final = tint' · light`.
7. Encode: `k` = quarter-stop exponent of `max(final) / max(max(tint'), 0.01)`;
   bytes 12–14 = `clamp(final · 255 / 2^(k/4))`, byte 15 = `clamp(k + 127)`;
   byte 4 = `sun · 255`.

Shader `[hlsl decorators/decorators]`:

```
ambient = color.rgb * exp2(color.a * 63.75 - 31.75) + simple dynamic lights
if (aux.w > 1)                                  // byte 4
    ambient += (PER_PLACEMENT ? 0.65 : saturate(dot(sun_dir, normal)))
               * sun_color * cloud * aux.w/255 / pi * color.rgb
```

Sun direction/colour constants come from scenario sky 0 (`setup_sun_constants(0)`),
the cloud gel from `skies[0]/cloud texture` at sampler 21 (address wrap,
filter 2) with VS c230 `[read X:0x8275CA08]`.

### 5.3 Draw

`c_structure_renderer::render_decorators` `[read X:0x8275CA08; loc
M:0x140831790]`, in the single-pass stage (round 1 stage 4), state z mode 0,
all colour writes, stencil mode 9.

- Off when the throttle `decorator fade dist scale` is 0.
- Wind: `get_wind_definition(camera)` → `s_wind_definition::update`,
  `setup_wind_constants` (§8).
- `D = max(0, |camera − sphere centre| − sphere radius) · 1.7186729 ·
  fov_pixel_linear_scale / decorator fade dist scale`.
- Loop: visible clusters in visibility order → the cluster's blocks. A block
  draws when its set has `max valid lod` ≥ 0, `D·scale[maxlod] +
  offset[maxlod] > 0`, and its sphere passes the cluster's visibility test.
- Per block constants: VS c240 = `position bounds min`, c241 = `position
  bounds size`, c243 = set translucency A/B/C, c249 = wave (shader 4 only), PS
  c13 = shaded dark/bright; texture 0 = set `texture`; cull none with render
  flag 0 `render two sided`.
- LOD and stipple, per block (the previewer's single-set logic, applied per
  block with `D`): the first LOD k with `f = D·scale_k + offset_k > 0` draws
  with stipple `255·min(f, 1)`; if `f < 1` and k < max LOD, LOD k+1 draws with
  the inverse stipple. LOD 0 with render flag 2 uses
  `render_with_decimation` (`[read X:0x8275DE48, loc M:0x140832580]`).

What the level adds over the single-set preview: the cluster/grid block build,
block-level culling by sphere, the per-block bounds for position decode, the
baked RGBE light + sun byte, and sky-0 sun/cloud constants.

Kit `[tag]`: scenario `decorators` = 1 element in all four levels (sets and
placement counts in §12); sbsp runtime decorator blocks empty.

## 6. Decals

Loose tags hold placements only; the game builds the geometry when a BSP is
activated.

Placement (scenario `decals[]`, 40 bytes) `[tag]`: `decal palette index`,
`manual bsp flags`, `rotation` (quaternion), `position`, `scale x`, `scale y`.

| Step | Function | Rule |
| --- | --- | --- |
| 1 bin by cluster | `c_decal_system::attach_resources_to_bsp_zone(scenario, bsp, …)` `[read X:0x82DBB6F0]` | empties sbsp `runtime decals`; sorts scenario `decals` (qsort, `compare_decals`); for each decal with `manual bsp flags` 0 or containing this BSP and a valid palette tag: test point = `position + 0.1·axis` (an axis of the rotation matrix, `adjust_decal_position`) → leaf → cluster; append a copy to `runtime decals` with its position replaced by the test point; each cluster records first index and count |
| 2 build | `c_decal_system::add_preplaced_decals_into_bsp(bsp)` `[read X:0x82DBC968]`, from `scenario_add_preplaced_decals_to_new_bsps_after_zone_switch` | per cluster, per runtime decal: `c_decal_system::place(decal_system tag, decal)` |
| 3 place | `place` → `create` `[read X:0x82DBDDF0, 0x82DBDED8]` | forward = −(rotation axis), up likewise; preplaced; `scale x/y`; optional random rotation and u/v mirror from the `decal_system` flags; `collide(position, forward)` gathers up to 16 collision results; one decal per `decal_system` `decals[]` entry; `build_mesh` clips the hit geometry (`build_mesh_fragment_recursive`, `smooth_mesh_fragment`, or `build_floating_quad` with `force quad`) |
| 4 bake | step 2 | each decal's vertices (`rasterizer_vertex_world`, 28 bytes) and 16-bit indices are copied into per-cluster buffers in the sbsp runtime decal geometry. Limits per cluster: 512 systems, 1024 decals, 20,480 vertices, 81,920 indices |
| 5 draw | `c_decal_system::render_all_preplaced(pass)` `[X:0x82DBD600, name]` | pass 0 into albedo/normal after structure albedo, pass 1 after static lighting (round 1 stages 5, 9) |

- `decal_system` flags that change the projection: `no structure collision`,
  `no instance collision`, `force planar`, `first material only`, `first
  collision only`, `respects negative scale x/y`
  `[read X: accessor names 0x82DC0CA8…0x83381EA0]`.
- `collide` and `build_mesh` bodies, depth bias and blend state were not read
  (open question 7). A previewer needs its own projector: clip structure
  triangles to the decal box (centre, forward, up, `scale x/y` × the decal
  definition's radius) and draw them with the `decal` render method.
- Kit `[tag]`: decals 677 / 63 palette entries (m35), 2096 / 124 (m50), 128 /
  103 (20_sword_slayer), 0 (forge_halo).

## 7. Lights

| Source | Runtime? | Created by | Evidence |
| --- | --- | --- | --- |
| scenario `light volumes[]` (+ palette of `light` tags) | yes | `lights_place(game mode)` in `game_create_objects` → `light_new_from_scenario`: position, Euler rotation, flags; skipped when the placement's short at +100 is 3 unless game mode is 5 or the `light` tag names a tag at +168 | `[read X:0x82B747B0, 0x82B740C0, 0x82B741B8]`. **0 placements in all four kit levels** `[tag]` |
| sbsp markers with a marker-light palette index | yes | `lights_add_structure_bsp_marker_lights(bsp)` → `structure_bsp_light_place`: `light_new_unattached(marker light palette tag, marker position, rotation)` | `[read X:0x82B74830, 0x82B748B0]` |
| `stli` `generic light instances[]`, `bungie light type` = 0 `default ligthmap light` and neither `rain volume` nor `has lens flare` | **bake only** | — | `[read X:0x82B74BA0]` |
| `stli` instances with `bungie light type` 1 `uber light`, 2 `inlined light`, 3 `screen space light`, 4 `rerender lights`, or flag `rain volume` / `has lens flare` | yes | `lights_add_max_light_in_lighting_info(bsp)` → `lighting_info_light_place`: `light_new_unattached(no tag, origin, −up/forward)` + `light_update_max_light(instance, definition)`; id = (bsp, instance) | `[read X:0x82B74B18, 0x82B74BA0]` |
| sbsp cluster `cheap light marker refs` | yes (cheap screen-space lights) | filled at BSP connect: each marker-light index is filed under the cluster containing the marker | `[read X:0x82FECAC8]` |

Both `stli` and marker paths are behind debug toggles that default on
(`debug_load_lighting_info_lights`, `debug_load_marker_lights`) `[inferred
default]`.

How a runtime light acts `[read X:0x826A3490, 0x826A4C90]`:

| `bungie light type` / light kind | Path | Cap (performance throttle) |
| --- | --- | --- |
| 1 uber light | the **analytical light** of whatever was baked with its index (`analytical light index` on clusters, instances, probes); animated through `user control` (§2.6 step 1) | — |
| 2 inlined ("simple") | `build_simple_light_draw_list` → shader constants consumed inside the static/single-pass shaders of structure, objects and decorators; colour, falloff and cone from the `stli` definition | `max gpu dynamic lights` |
| 3 screen space | `render_screenspace_light` over albedo/normal/depth; `screen space light has specular` adds specular | `max screenspace dynamic lights` |
| 4 rerender ("cpu") | `render_cpu_light_with_shadow`: structure and objects re-drawn with the `dynamic_light*` entry points (pass 5), optional shadow map | `max cpu dynamic lights` |
| cheap lights (markers) | `render_cheap_screenspace_lights_from_draw_list` | with screen space |

- Lights are sorted and faded by priority to the cap
  (`fade_and_process_highest_priority_visible_lights`, not read).
- Lens flares: `stli` instance `lens flare reference` with flag `has lens
  flare`, and `light` tags' own flares; drawn in the lens-flare stage (round 1
  stage 16) `[tag field]`, `[inferred path]`.
- `stli` at run time: `generic light definitions` / `instances` for the three
  paths above and for analytical-light lookup; per-instance imposter infos
  (round 1).

The previewer already has inline simple lights and screen-space lights for
objects; a level adds the `stli` instance list as their source and makes
structure a receiver.

## 8. Effects and ambient things

| Thing | Finding | Evidence |
| --- | --- | --- |
| Effect scenery | ordinary objects (type 13) created by §1; the placement has only object data + multiplayer data. What draws is the `effect_scenery` tag's own attachments (effects, lights) `[inferred: no place proc, datum has no extra fields]` | `[tag scenario_effect_scenery_block]` |
| Sound scenery | objects (type 9); no geometry | `[read X:0x8322BE50]` |
| Sky objects | one per `skies[]` active on a loaded BSP | §1.3 |
| Flocks | `flocks_initialize_for_new_structure_bsp(mask)`: every `flocks[]` whose `bsp` is being activated and whose flag 0 `not initially created` is clear → `flock_place`. Boids are `creature` objects (or big-battle units) produced over time from `sources` at `production frequency bounds`; campaign/firefight only via `ai_place` too | `[read X:0x838B9680, 0x837EF4A8]`; m35 28 flocks, m50 13 `[tag]` |
| Creatures (placed) | type 11 through §1; 0 placements in all four levels | `[tag]` |
| Wind | `get_wind_definition(camera position)`: the `wind` tag of `structure bsps[bsp of the camera's cluster]/wind`, else the game-globals default; one wind for the whole view, updated each frame. Feeds decorators (`setup_wind_constants`), and through the same globals cloth/antennas `[inferred for the latter]` | `[read X:0x8305B7E8, 0x8275CA08]` |
| Cheap particle emitters | scenario `neuticles` + palette; entries with a missing palette tag are deleted at postprocess; 0 in all four levels | `[read X:0x82F35288]`, `[tag]` |
| Weather / rain | not traced this round (round 1 §9 stands); `weather palette` has 1 entry only in m50 | `[tag]` |
| Scenario-level looping effects | none found: the scenario has no effect-placement block besides effect scenery and neuticles | `[tag: scenario block list]` |
| Structure BSP `environment objects` | become scenario placements | §1.2 |

## 9. AI and scripted spawns

`ai_place(game mode)` runs only for game modes 1 and 3 (campaign, firefight)
and not for predicted clients `[read X:0x837EF4A8]`:

| Call | Effect at load |
| --- | --- |
| `squads_create_for_new_map` `[read X:0x83885210]` | every scenario squad with flag 4 **`initially placed`** → `squad_create` |
| `flocks_create_for_new_map` | flocks (§8) |
| `clumps_create_for_new_map`, `ai_cues_place_for_new_map`, `performances_place_for_new_map` | no drawn objects of their own `[inferred from names]` |

Everything else (most squads, vehicles spawned by squads, scripted
`object_create`, placements flagged `not automatically`) waits for a script.
In m35 **no squad has `initially placed`** (156 squads) and 27 of 28 flocks
are `not initially created` `[tag]`: at load a campaign level holds no AI at
all. A static preview shows automatic placements (§1.4) and nothing scripted.

## 10. Draw distance, LOD and fade

`compute_lod_and_alpha(object, distance d, …)` `[read X:0x83070C08; not
re-read in MCC]`, model (`hlmt`) fields, `thr` = current performance
throttles:

```
fade (d, D, f, maxband, s) = saturate((D*s - d) / (min(D*s*f, maxband) + 1e-4))
fade2(d, D, f, minband, s) = saturate((D*s - d) / max(D*s*f, minband))
two  (d, far, near, s)     = saturate((d - far*s) / min(near*s - far*s, -1e-4))
```

| Output byte | Formula |
| --- | --- |
| model alpha | `two(d', disappear distance + thr.object imposter cutoff offset, begin fade distance + same, thr.object fade modifier)` |
| imposter alpha (needs `imposter model` and `imposter policy` ≠ `never`) | policy `always`: `model alpha · c`, model alpha := 0. Policy `default`: `i = fade(d, imposter render distance, 1.0, 2.0, thr.object fade modifier)`; imposter = `(1 − i) · model alpha · c`; model alpha kept only while `i > 0` |
| instance alpha | `min(model alpha, fade(d, instance disappear distance, 0.7, 4.0, thr.instance fade modifier))` |
| midrange / close detail | `fade(d, midrange detail disappear distance \| close detail disappear distance, 0.5, 1.0, thr.object detail fade modifier) · model alpha`; a zero byte rejects parts flagged for that band (part flag masks 16 / 32) |
| shadow alpha | §3 |

`c = min(1, 1.25 − 1.25·k)`, k a per-object 0–1 byte (camo-like) `[inferred
meaning]`.

- The model draws stippled by its alpha; the imposter draws stippled by the
  inverse of its alpha byte `[read X:0x82742878, M:0x140885320]`. Stipple
  flags add bit 6 for a render-modifier flag and bit 3 for an entry-point
  flag.
- Model LOD selection among render-model region permutations/LODs was not
  read this round (open question 8).

Object imposters `[read X:0x82743B30, 0x8278C878; M:0x1408137D0 order
confirmed; M:0x140814290 not decompilable]`:

- Drawn in the single-pass stage after instance imposters, before big-battle
  squads (`c_imposter_renderer::render(user, pass)`, both builds).
- Geometry: the `imposter model` render model (`render_imposter_meshes`).
- Lit with the object's own lighting sample
  (`setup_per_object_render_state` with detail level 1) — the same constants
  as §2.6; PS c60–63 = up to four change colours; PS c181 = `1 − imposter
  alpha byte / 255`.
- Extra inputs: sampler 1 = sky 0 cloud texture (PS c74 cloud constant),
  sampler 0 = rasterizer-globals material texture, samplers 2/3 = the camera
  cubemap pair (§4.2), PS c180.w = its blend.
- Pass 2 variant: colour writes rgb only, z mode 1, blend mode 15.

Instance imposters `[read M:0x1408138E0]`: MCC agrees with round 1 — explicit
shader 117, vertex type 26, entry 0 then entry 1, stencil mode 9, stipple
flags 160 with inverted fade.

MCC settings: nothing in these functions reads an MCC-only switch; the
throttle tag is the lever (`object fade modifier`, `object detail fade
modifier`, `object imposter cutoff offset`, `instance fade modifier`, the
co-op multiplier) `[tag performane_throttle_block]`.

## 11. Device machines and controls at rest

`device_place(object, device data)` `[read X:0x82C32690; loc M:0x140E0B330]`:

| Value | From |
| --- | --- |
| power | `device data/power group` → that `device groups[]` element's `initial value`. No group: 0.0 with flag 1 `initially off (0.0)`, else 1.0 |
| position | `device data/position group` → its `initial value`. No group: 1.0 with flag 0 `initially open (1.0)`, else 0.0 |
| flag 2 `can change only once` | passed to the private group |
| flag 3 `position reversed` | device flag 0 |

Both values are copied to the device (`device.power`, `device.position`) at
placement. The pose is the machine's position animation evaluated at
`position` `[inferred: the position → animation step in `machine_new` /
device update was not read]`. Kit: m35 and 20_sword_slayer have no device
groups, m50 has 2 `[tag]`; so nearly every door rests at position 0 unless
`initially open`.

## 12. Kit data check

Counts by `blam-tag-shell block … count` `[tag]`:

| Block | m35 | m50 | forge_halo | 20_sword_slayer |
| --- | --- | --- | --- | --- |
| structure bsps / zone sets | 14 / 24 | 13 / 18 | 2 / 1 | 3 / 1 |
| object names | 143 | 546 | 0 | 51 |
| scenery / palette | 122 / 32 | 407 / 52 | 19 / 20 | 245 / 28 |
| bipeds / palette | 6 / 3 | 24 / 3 | 0 / 0 | 0 / 1 |
| vehicles / palette | 14 / 13 | 5 / 11 | 0 / 11 | 4 / 1 |
| equipment / palette | 24 / 7 | 45 / 5 | 0 / 4 | 8 / 2 |
| weapons / palette | 13 / 13 | 43 / 17 | 0 / 21 | 23 / 20 |
| machines / palette | 19 / 8 | 87 / 14 | 0 / 1 | 4 / 3 |
| terminals / palette | 2 / 2 | 2 / 2 | 0 / 0 | 0 / 0 |
| controls / palette | 21 / 2 | 37 / 4 | 0 / 1 | 3 / 1 |
| sound scenery / palette | 118 / 27 | 166 / 16 | 19 / 6 | 359 / 20 |
| giants, creatures | 0, 0 | 0, 0 | 0, 0 | 0, 0 |
| effect scenery / palette | 36 / 37 | 94 / 20 | 30 / 26 | 4 / 4 |
| crates / palette | 234 / 25 | 196 / 43 | 0 / 135 | 98 / 65 |
| device groups | 0 | 2 | 0 | 0 |
| light volumes | 0 | 0 | 0 | 0 |
| map variant palettes | 0 | 0 | 16 | 8 |
| decals / palette | 677 / 63 | 2096 / 124 | 0 / 0 | 128 / 103 |
| decorators (element) | 1 | 1 | 1 | 1 |
| cubemaps | 121 | 146 | 25 | 59 |
| airprobes (scenario) | 428 | 303 | 129 | 43 |
| squads / character palette | 156 / 27 | 245 / 29 | 0 | 0 |
| flocks / flock palette | 28 / 4 | 13 / 11 | 0 | 0 |
| designer zones | 32 | 30 | 0 | 0 |
| atmosphere / weather palette | 1 / 0 | 2 / 1 | 1 / 0 | 1 / 0 |
| neuticles, lighting zone sets | 0, 0 | 0, 0 | 0, 0 | 0, 0 |

Confirmed against real values `[tag]`:

- Placement datum layout and enums (§1.6) — `m35 scenery[3]`: flags 0xB0,
  `bsp policy` 2, `manual bsp flags` 0x1FFF, `can attach to bsp flags` 0x1FFF,
  object id {60497624, bsp 5, type 6, source 0}, variant `default`,
  `Lightmapping policy` 0.
- Resource tags mirror the scenario in m35 (§1.1); all 21 references set in
  m35 and forge_halo.
- Left to the cache build / BSP connect (empty in loose tags): `cluster
  cubemaps`, instance `cubemap sample 0`, decorator runtime blocks and
  instance buffers, `runtime decals` and their geometry, cluster
  `cheap light marker refs`, and (360 only) `object fake lightprobes`.

Census of m35 and 20_sword_slayer (scripts in the scratch `census/` folder)
`[tag]`:

| Topic | Finding |
| --- | --- |
| Placement flags | only bits 0, 4, 5, 7, 8, 9 occur. **Bits 6 `never placed`, 10 `pvs bound`, 11 `startup` never occur**, so the global pass (§1.3 step 1) creates nothing in these levels. `not automatically`: m35 scenery 17, vehicles 7, machines 5, crates 2, terminals 1; none in 20_sword_slayer |
| `object id/source` | only 0 (structure) and 1 (editor). m35: 65 scenery + 1 crate are structure-sourced, all flagged 0xB0 (three locks) |
| Environment objects | m35: 103 over 4 BSPs, every one matches a scenario placement by `unique id`. m35_130's 37 repeat m35_120's ids and are stored once (origin bsp 9, `manual bsp flags` 0x0600) — the merge of §1.2 |
| Parents | only 3 placements have a `parent object` (20_sword_slayer effect scenery; 1 with a marker) |
| Scale | 5 m35 scenery have a scale other than 0/1 (12, 1.5 ×3, 0.5) |
| Change colours | `active change colors` is 0 on every placement; `variant name` set on 80 m35 scenery, 25 crates |
| Policies | placement `Lightmapping policy` and `Pathfinding policy` are `Tag Default` on every scenery in m35, m50 and 20_sword_slayer |
| Scenery probes | matched by `object id`: m35 67 of 122 scenery, 20_sword_slayer 237 of 245. Unmatched m35 scenery are mostly the manual-BSP structure objects (31) and 5 whose tag policy is `Dynamic` |
| Machine probes | m35 17 of 19, 20_sword_slayer 1 of 4; every element has exactly 1 inner probe |
| Airprobes | Lbsp `airprobes` total = scenario `airprobes` (428 / 43), names all known |
| Devices | no power group anywhere; position group only in m50 (12 machines, 1 control). `device data/flags`: m35 machines 0 ×12, `initially open` ×1, `initially off` ×6 |
| Multiplayer data (20_sword_slayer, 389 placements) | `game engine flags` 0 on all; symmetry 0 on 388; `spawn flags` 0x04 `hide unless megalo required` on 159 (scenery 91, crates 68), `unique spawn` on 4 weapons; 171 have a `megalo label` (team_only 40, ffa_only 16, inf_spawn 15, koth_hill 13, stp_flag 11 …). **These 159 are mode props**: a neutral preview should hide placements with spawn flag 2 unless it picks a mode |
| `map variant palettes` | forge_halo 16 palettes, 145 entries, 348 variants, 341 distinct object tags (258 crates); entry = `name`, `variants[]` {`display name`, `object`, `variant name`}, `maximum allowed`, `price per instance` |
| Decorators | m35 136,310 placements in 8 sets (m35_bushes 105,381); 20_sword_slayer 1,251 in 5 sets. Stored `bsp index` / `cluster index` are stale (e.g. −65535) and must be ignored, as the engine does (§5.1) |
| Decals | m35 677 (6 palette entries are null), 20_sword_slayer 128 using 42 of 103 palette entries |
| Cubemap bitmaps | 32×32 cube maps, a8r8g8b8, 5 mips; m35 111 images over 12 BSP bitmaps for 121 scenario cubemaps; `registration point` is a distinct 16-bit pair per image (the checksum of §4.1; see open question 15) |
| sbsp runtime blocks | zero in all 17 BSPs: decorator sets/groups, runtime and preplaced decals, cluster cubemaps, marker light palette, cheap light refs, every instance `cubemap sample 0` (19,017 instances) |
| Markers | 8 in total, all type 5; `marker light palette index` −1 everywhere → **no marker lights in these levels** |
| `stli` | m35_080: 12 definitions, 35 instances = 27 `default ligthmap light` + 8 `uber light`; flags 0x2 only; 19 carry a `lens flare reference`. 20_sword_slayer bsp 0: 41 / 224 = 113 lightmap, **106 `screen space light`**, 5 uber; 77 with specular |
| Squads (m35, 156) | flag 4 `initially placed` is **never set**; 111 use a `template` |
| Flocks (m35, 28) | 27 have `not initially created`; 1 is placed at BSP load |
| Wind | m35: one `wind` tag on 10 of 14 BSPs; 20_sword_slayer none |

Export caveat: `blam-tag-shell export` omits composite fields (points,
Eulers, quaternions, colours); positions were read with `get`.

## 13. Open questions

1. **Resource field tables.** The per-type lists of (kind, scenario block,
   resource block) are built by static initialisers; not dumped. Needed only
   to know exactly which of kinds 3/5/6 apply to which block. Tried: reading
   the table statically in MCC (uninitialised).
2. **Designer zones and non-BSP zone sets**: how
   `object_placement_prepare_for_non_bsp_zone_set_switch` filters placements
   (m35 has 32 designer zones). Not read.
3. **Scenery `Lightmapping policy` (`Per-Vertex`)**: `scenery_lightmapping_policy`
   `[X:0x82CA9808]` reads the *tag's* policy for
   `scenery_initialize_lightmap_object_index`; no run-time reader of a
   per-vertex object lightmap was found and the Lbsp has no block for one.
   Believed bake-side only; not proven.
4. **Global string id 383** (the airprobe name that means "blend nearest").
   The string table is built at run time.
5. **Object two-pass vs single-pass** (`e_object_entry_point_flags`) and the
   exact arguments objects pass to `select_mesh_entry_point_for_pass`.
6. **Shadows**: the blurry-shadow path, the shadow-apply shader, what
   `high_quality_shadows` changes for object shadows, and dynamic-light
   shadow maps were not read.
7. **Decal projection**: `c_decal_system::collide`, `build_mesh` and the
   draw state. The spec above is enough to place and orient, not to reproduce
   clipping bit for bit.
8. **Model LOD choice** inside a render model and `compute_lod_and_alpha` in
   MCC (360 only); MCC `render_object_imposters_begin` (0x140814290) and
   `light_placement` (0x1407FA960) would not decompile.
9. **Built-in map variants** are not in the kit; the `.mvar` container and
   bit-packing were not read (`c_map_variant::decode` `[X:0x830F8358]` is the
   reader).
10. **`not initially placed`** and megalo-driven visibility of multiplayer
    objects.
11. **Device pose**: position → animation frame; machine `door open time`
    and automatic doors at rest.
12. **Weather binding** and scenario `weather dumplings` (0 in the kit levels).
13. **`sub_1407FCA80`** (MCC), called after decorator lighting per BSP — not
    identified (likely buffer rebuild).
14. **Flock steady state**: how many boids exist a moment after load
    (production is over time); a static preview has no natural frame to show.
15. **`fast_checksum_3`** `[X: called from 0x8306E2E0]` was not read. It is
    the only link from a scenario cubemap to its bitmap image (§4.1); simple
    CRC/xor/sum guesses over the position do not reproduce the stored
    `registration point`s. Must be read before cubemaps can be assigned.
16. **`stli` lens flares on bake-only lights**: m35_080 has 19 instances with
    a `lens flare reference` but type 0 and no `has lens flare` flag, which by
    §7 creates no runtime light. Either a load-time step sets the flag or
    those flares never show; not traced.
17. **Run-time rebuild of `can attach to bsp flags`** (§1.5):
    `scenario_placement_update_bsp_attachment` and
    `object_placement_find_initial_location_bsp_mask` were not read.

## Appendix A — MCC ids and slots seen this round

| Id / slot | 360 | Use |
| --- | --- | --- |
| texture slots 20, 21 | samplers 16, 17 | dynamic cubemap current / previous |
| 0x570001 | PS c15 | `dynamic_environment_blend` (w = blend) |
| 0x550000 (4), 0x500000 (4) | PS c1–4, VS c240–243 | object vMF (terms[3] = 1, terms[11] = t) |
| scenario +1812 | +1856 | `new lightmaps` tag index |
| Lbsp +300 / +312 / +324 | +288 / +300 / +312 | `airprobes` / `scenery probes` / `device machine probes` |
| object +412 / +416 | +416 / +420 | airprobe ref / stock probe ref |

## Appendix B — functions named in `reach_tag_test.exe.i64`

`object_placement_create_active_zone_set_objects` 0x140D31560,
`object_placement_create_global_objects` 0x140D31B90,
`object_placement_initialize_for_new_structure_bsp` 0x140D32D00,
`object_placement_initialize_pvs_bound_objects` 0x140D32D60,
`get_runtime_object_placement_policy` 0x140D30CA0,
`scenario_object_is_placed_globally` 0x140D34D90,
`scenario_object_has_persistent_state` 0x140D34CE0,
`object_new_from_scenario` 0x140D4CF70,
`object_placement_data_new_from_scenario_object` 0x140D321A0,
`c_map_variant__can_place_scenario_object` 0x1402151A0,
`c_map_variant__register_scenario_object` 0x14021C4F0,
`scenario_postprocess` 0x1400FFAD0, `scenario_merge_scenario_resources`
0x140109B50, `…_internal` 0x140109B70, `scenario_resource_load` 0x14010A7F0,
`scenario_resource_merge` 0x14010A9E0,
`structure_bsp_connect_to_scenario_resources_locked` 0x140128A20,
`structure_bsp_build_decorators_from_scenario` 0x140125FD0,
`structure_bsp_build_cubemaps_from_scenario` 0x140356DF0,
`structure_bsp_light_decorators_from_scenario` 0x1407FC790,
`decorator_light_placement` 0x1407FA960,
`s_decorator_lightmap_sampler__initialize_for_new_structure_bsp` 0x1407FA8D0,
`c_decorator_lod_renderer__render_with_decimation` 0x140832580,
`c_structure_object_synchronizer__ctor` 0x140102B20,
`lights_prepare_for_object_static_new` 0x140E589E0,
`lights_airprobe_lighting_at_point_new` 0x140E57CC0,
`lights_distant_lighting_at_point_new` 0x140E57DF0,
`lights_sky_lighting_at_point_new` 0x140E59370,
`c_geometry_sampler__sample_air_probes` 0x1406BAEA0,
`c_geometry_sampler__sample_one_air_probe` 0x1406BBCA0,
`c_lighting_interface__setup_object_lighting_for_pass` 0x14087E910,
`s_lightmap_sample__construct_analytical_light_from_dualvmf` 0x140828CD0,
`interpoloate_lightmap_sample` 0x140826930, `object_refresh_lighting`
0x140827220, `c_object_renderer__setup_per_object_render_state` 0x140885320,
`render_method_submit_dynamic_cubemap` 0x140817F70,
`c_imposter_renderer__render_instances` 0x1408138E0,
`c_imposter_renderer__render_object_imposters_begin` 0x140814290,
`device_place` 0x140E0B330.

MCC `tool.exe` (not renamed): `scenario_merge_scenario_resources_internal`
0x140AD8590, `scenario_resource_load` 0x140AD9210,
`structure_bsp_connect_to_scenario_resources_locked` 0x140B13110,
`structure_bsp_build_decorators_from_scenario` 0x140B106C0,
`structure_bsp_build_cubemaps_from_scenario` 0x140E62B10, decorator lighting
0x141151440, structure-object synchroniser 0x140B42AA0.
