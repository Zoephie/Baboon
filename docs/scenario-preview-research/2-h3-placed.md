# Halo 3 (MCC) — what stands in a level: placed objects, their lighting, decorators, decals, lights, effects

Round 2 of the scenario-preview research. Round 1 (`1-h3-level.md`) covers the level itself (structure, lightmaps,
sky, fog, post chain); this report covers everything placed in it and builds on round 1 without repeating it.
"Round 1 §x" / "round 1 E.x" refer to that file.

## 0. Sources, marks, who derived what

| Mark | Meaning |
|---|---|
| `[read]` | Read in code. "Ares `file:line`" = `/Users/camden/Source/MonkeyNuts/Ares/source/…` (2014-era decompilation of Halo 3 MCC). **G** `0x18…` = current `halo3.dll` (`~/Halo/halo3_mcc/halo3.dll.i64`). **T** `0x14…` = MCC `tool.exe`. **S** `0x14…` = MCC `halo3_sapien.exe`. "HLSL `name`" = the kit's `tags\shaders\<name>.hlsl_include`. "✓" after a G address = the Ares logic was re-read there and matches. |
| `[tag]` | Seen in a kit tag under `~/Halo/halo3_mcc/tags` (tag + field named). |
| `[inferred]` | Not read; reasoning stated. |

* **MCC wins.** Differences from Ares are called out ("MCC ≠ Ares").
* The March-2007 Xbox 360 database was **not opened** this round (two-database limit; Ares supplied the names).
* Many large functions in G and T refuse to decompile ("function frame is wrong"); those were read as disassembly
  and are marked "(asm)". Nothing was undefined or retyped in any database.
* Names written into the databases this round (all saved): G about 155 (Ares names; `_mcc` suffix = descriptive
  name for a function Ares lacks), T about 45, S 19. The function index is Appendix F.
* Object type numbers used throughout: 0 biped, 1 vehicle, 2 weapon, 3 equipment, 4 terminal, 5 projectile,
  6 scenery, 7 machine, 8 control, 9 sound_scenery, 10 crate, 11 creature, 12 giant, 13 effect_scenery.
* Two levels were measured: **G-map** `levels\multi\guardian` and **B-map** `levels\solo\020_base` (§13).

**Who derived what.** Sections 1.1–1.6, 1.10, 2, 3, 5 (except 5.6), 7, 9, 10 (except the Sapien rows), 11, 12 and
13 were derived by five sub-agents working in parallel (placement; lighting/shadows/LOD; decorators; lights and
effects; kit data) and edited into this report; they are marked *(sub-agent)* in their headings. Sections 1.7–1.9,
1.11, 4, 6, 8, the Sapien checks, the tool-side bakes and the cross-checks between parts were derived by the
main author. Conflicts between parts were resolved against the code and are noted where they occur.

### 0.1 Findings that shape the plan

1. **The tools rebuild the runtime data from loose tags at load, and the game does not.** In `tool.exe` and
   Sapien, loading a scenario "for runtime" (a) merges the `scenario_*_resource` tags over the scenario's inline
   blocks — **the resource tags win** (§1.8); and loading each structure BSP then (b) copies the scenario's
   per-cluster palette indices into the sbsp (§8), (c) bakes decorators (§5; skipped while Sapien's editor
   predicate holds), (d) builds the cluster cubemap lists (§4), and (e) runs a per-BSP "attach" pass over the game
   systems that builds the sbsp's runtime decals (§6), each placement's `can attach to bsp flags` and each sky's
   `active on bsps` (§1.7), and lights the decorators (§5.3). `halo3.dll` contains none of these builders: it
   reads their output from the cache file. A previewer on loose tags has to do (a)–(e) itself.
2. **Placed objects** are created by one walker over 14 object types in a fixed order, through three paths
   (startup, per-BSP, PVS-bound). The only placement-flag tests are *not automatically*, *never placed*,
   *create at rest*, *pvs bound*, *startup*; **there is no difficulty test** in MCC. BSP membership is the
   precomputed `can attach to bsp flags`, which loose tags hold only partially (§1).
3. **A multiplayer map shows only its scenario placements**; the `mv … palette` blocks are the Forge menu and
   budget. Spawn points are hidden by a definition flag; goal objects are filtered by game type (§1.10).
4. **Object lighting** is one state per root object chosen by a fixed order: sky flag → airprobe flag → named
   airprobe → per-object scenery/machine probe → a ray onto structure and a single unfiltered lightmap texel →
   airprobe blend → sky probe → default probe. It is 9 SH terms × RGB plus a dominant light; nothing is
   subtracted on the CPU. MCC reads the probe blocks from each **`scenario_lightmap_bsp_data`**, not from the
   `scenario_lightmap` (§2).
5. **Objects never draw with `static_per_pixel` / `static_per_vertex`.** The lit pass asks for
   `static_prt_quadratic` and each mesh narrows it by its PRT vertex type (§2.5).
6. **Object shadows** are a per-caster orthographic depth map (16–512 px) applied as a screen-space box against
   depth and normals; bipeds, vehicles and weapons cast by default (§3).
7. **Instance cubemap indices are import-time data, not cache-build output**: the structure importer assigns the
   nearest scenario cubemap (or the `~ci<N>` suffix of the instance name). The value in the loose tag is final —
   0 on every Bungie-era map (§4).
8. **Decorators**: the bake (grouping, 16-byte instance, 10-ray light gather with a bounce lobe, RGBE) and the
   draw are fully specified; MCC scales fade distances by resolution; eight differences from Baboon's current
   packing are listed (§5).
9. **Decals**: the per-decal runtime fields and the scenario → sbsp bake were read; the baked origin is pushed
   0.1 world units along the placement's up axis; decals are stencil-masked off decorators (§6).
10. **Lights**: three sources (scenario `light volumes`, **sbsp marker lights**, object attachments); two draw
    paths (a constant list of "simple" lights, and a per-light shadowed pass for flagged frustum lights) (§7).
11. **Without a script a level shows**: automatic placements, flocks, effect scenery, placed lights, decals,
    decorators. It does not show squads (only `initially placed` ones spawn; none in B-map), *not automatically*
    placements, or cinematic objects (§9, §10).

---

## 1. Placement → object creation

### 1.0 MCC vs Ares (MCC wins) *(sub-agent)*

| Thing | Ares | Current MCC (G + kit definitions) | Evidence |
|---|---|---|---|
| `placement flags` bits | 12 bits, three difficulty bits at 1–3 | **9 bits, no difficulty bits**: 0 not automatically, 1 lock type, 2 lock transform, 3 never placed, 4 lock name, 5 create at rest, 6 store orientations, 7 pvs bound, 8 startup | `[read]` G `0x18037867C` tests bits 3, 5; `0x180378DC0`, `0x18037915C` test 0x1, 0x80, 0x100; S `0x14095DCA0` tests 0x1, 0x80 |
| **Kit tag files on disk** | — | the embedded layout still has 12 options (`unused0..2` at bits 1–3): in the file `create at rest` = 0x100, `pvs bound` = 0x400, `startup` = 0x800 | `[tag]` `options` on guardian `scenery[0]/object data/placement flags`. **Read flags by option name from the tag's own layout, never by bit number.** |
| Palette entry size | 48 | 16 (one tag reference) | `[read]` G `0x18037867C`; def |
| Machine / terminal / control placement | 112 / 96 / 100 bytes, no permutation data | **136 / 120 / 120**; `permutation data` at 0x54, device data at 0x6C | `[read]` G type table; def |
| Max placements | machine 400, sound scenery 256 | machine **600**, sound scenery **512** | `[read]` G type table |
| Device flags / machine flags | 5 / 7 | 6 (+ `closes without power`) / 9 (+ `ignores ai`, `never closes on player`) | `[read]` G `0x180394554`, `0x1803A5450` |
| Scenario block offsets; editor branches | cache layout; present | = tag layout; compiled out of G, present in S | `[read]` |

### 1.1 Object type table *(sub-agent)* `[read]` G `off_180815160` (14 pointers; +0xE placement block offset, +0x10 palette offset, +0x12 element size, +0x14 max)

| # | type | placements @ | palette @ | size | max | default BSP policy | permutation | persistent | MP props @ |
|---|---|---|---|---|---|---|---|---|---|
| 0 | biped | 0xCC | 0xD8 | 116 | 256 | always | yes | yes | — |
| 1 | vehicle | 0xE4 | 0xF0 | 168 | 256 | always | yes | yes | 0x74 |
| 2 | weapon | 0x114 | 0x120 | 168 | 128 | always | yes | yes | 0x74 |
| 3 | equipment | 0xFC | 0x108 | 140 | 256 | always | no | yes | 0x58 |
| 4 | terminal | 0x150 | 0x15C | 120 | 20 | origin | yes | yes | — |
| 5 | projectile | — | — | — | 0 | — | — | — | — |
| 6 | scenery | 0xB4 | 0xC0 | 180 | 2000 | origin | yes | only if model has damage info | 0x80 |
| 7 | machine | 0x138 | 0x144 | 136 | 600 | origin | yes | yes | — |
| 8 | control | 0x168 | 0x174 | 120 | 100 | origin | yes | yes | — |
| 9 | sound_scenery | 0x180 | 0x18C | 112 | 512 | origin | no | no | — |
| 10 | crate | 0x5BC | 0x5C8 | 176 | 1536 | always | yes | yes | 0x7C |
| 11 | creature | 0x5FC | 0x608 | 84 | 128 | always | no | yes | — |
| 12 | giant | 0x198 | 0x1A4 | 132 | 32 | always | yes | yes | — |
| 13 | effect_scenery | 0x1B0 | 0x1BC | 84 | 512 | origin | no | no | — |

Type masks `[read]` G: policy-always 0x1C0F (also T `0x140D24380`), permutation 0x15D7, persistent 0x1D9F
(`0x1803796FC`), forced-at-rest 0x1CDF, multiplayer / map-variant 0x44E. `light volumes` (0x1C8) is not an
object type (§7).

**Order**: types 0 → 13, each block in index order; then one pass that attaches children whose parent now
exists (§1.5). `[read]` G `0x180378DC0`, `0x18037915C`.

### 1.2 Functions *(sub-agent; S column by the main author)*

| Ares name | G | S | Role |
|---|---|---|---|
| `object_placement_create_global_objects(mode, test_existing)` | `0x180378DC0` | `0x14095E310` | creates **startup** placements; from `game_create_objects` (map load, MP round reset; Ares `game/game.cpp:1033`) |
| `object_placement_initialize_for_new_structure_bsp` | `0x18037817C` | `0x14095EF90` | string "placing objects on bsp"; calls the next with mode 1 (mode 2 = skies only while a cinematic suppresses creation) |
| `object_placement_create_active_zone_set_objects(mode)` | `0x18037915C` | `0x14095DCA0` | skies, then the non-startup placements of the active BSPs |
| `object_placement_prepare_for_new_zone_set(old, new)` | `0x1803781DC` | — | limbo / delete on switch |
| `object_placement_prepare_for_non_bsp_zone_set_switch` | `0x18037846C` | — | deletes objects whose definition is not in the pending zone's tag set |
| `object_placement_data_new_from_scenario_object` | `0x18037867C` (asm) | — | the filter + field copy |
| `object_new_from_scenario_internal` | `0x18034B294` | `0x140950680` | `object_new` (G `0x180341AE8`) → `object_type_place` → name list |
| `scenario_objects_synchronize_parent_placement` | `0x180379874` | — | end of both walkers |
| (pvs-bound creator) | `0x180340260` | — | Ares `objects/objects.cpp:1085–1105` |

### 1.3 Creation tests *(sub-agent)*

| # | Test | Where |
|---|---|---|
| 1 | **Global path**: `!not automatically && startup && !pvs bound`. With `test_existing`, skip if the object id already has an object. | `[read]` G `0x180378DC0` |
| 2 | **Zone-set path**: not already an object; `!pvs bound`; not a global one (1); `can attach to bsp flags & mask ≠ 0`; `!not automatically`. `mask` = active BSPs, except in mode 1 for a *persistent* placement (named, or a persistent type, §1.1): `active & ~ever_processed` (placed once per BSP per map load). | `[read]` G `0x18037915C`; S `0x14095DCA0` (same tests) |
| 3 | **PVS-bound**: neither walker creates them in the game. Created when an sbsp cluster listing the placement (`pvs bound object references`) becomes active; deleted when the object deactivates. | `[read]` Ares `objects/objects.cpp:1085–1105, 7898–7903`; G `0x180340260` |
| 4 | Palette index NONE, or the name already has a live object → nothing. | `[read]` G `0x18034B294` |
| 5 | `never placed` or palette reference NONE → fail (also blocks script creation). | `[read]` G `0x18037867C` |
| 6 | Multiplayer only (game mode 2): §1.10 filters. | same |
| 7 | Definition tag not available in the active zone set → `object_new` refuses. | `[read]` Ares `objects/objects.cpp:1899`, `object_placement.cpp:1281` |
| 8 | **No difficulty test exists** for object placements. | `[read]` only bits 0, 3, 5, 7, 8 are tested |

Not created at load: `not automatically` placements (scripts, AI and cinematics create them;
`hs_object_create_folder_internal` G `0x180258D48` creates by **`editor folder`**, Ares
`hs/hs_library_external.cpp:1427`) and anything in an inactive BSP.

Designer zones `[tag]` B-map: `designer zones[]` hold palette indices per type; `zone sets[]` hold `required` /
`forbidden designer zones` masks (the debug sets "all", "000"… have 0 / 0). Test 7 is the runtime effect;
"a palette entry in a designer zone the zone set does not require is not created" is `[inferred]`.

### 1.4 Zone-set switch and BSP policy *(sub-agent)* `[read]` G `0x1803781DC` (= Ares `object_placement.cpp:364–425`)

For each parentless object with a scenario source: runtime policy never (−1) → gone; always (0) → stays;
origin (1) / manual (2) → stays iff **`can attach to bsp flags & new mask`**. Players always stay. Not staying:
persistent (named, sky, or a persistent type) → put in limbo and flagged to reconnect; otherwise deleted. In
limbo + staying + flagged → taken out of limbo. Then the new BSPs run the zone-set path (§1.3 row 2).
`origin bsp index` and `manual bsp flags` are **not read** by the game's placement functions; they are inputs to
the tool-side fill of `can attach to bsp flags` (§1.7).

Runtime policy from `bsp policy` `[read]` G `0x18037867C`, T `0x140D24380`: `always placed` → 0;
`manual bsp placement` → 2; `default` → by type (always for the 0x1C0F types, origin for the rest) when the
source is structure or editor, else −1.

### 1.5 Field application *(sub-agent)* `[read]` G `0x18037867C` unless noted

| Datum | Rule |
|---|---|
| position | `position`; if `parent id/parent object` names a live object other than itself → **the parent's world-matrix position** |
| rotation | `forward`, `up` from (yaw y, pitch p, roll r), G `0x1800A1540` → `0x18011FCE8`: forward = (cy·cp, sy·cr − sp·sr·cy, sp·cr·cy + sy·sr); left = (−sy·cp, sp·sr·sy + cy·cr, cy·sr − sp·cr·sy); up = (−sp, −cp·sr, cp·cr) |
| scale | `scale > 0 ? scale : 1.0` (0 is the normal stored value: 2,091 of 2,255 placements `[tag]`) |
| parent | after creation `object_attach_to_marker(parent, parent marker, child, connection marker)` (G `0x180343FF8`; Ares `objects.cpp:2271`). A child made before its parent is fixed by the sync pass: unplace, reinitialise from a rebuilt placement, place (Ares `object_placement.cpp:1737–1778`) |
| variant | `variant name`; empty → the definition's `default model variant` (Ares `objects.cpp:3804–3817`) |
| change colours | bit i of `active change colors` → colour i = `rgb_color` bytes (R = bits 16–23, G = 8–15, B = 0–7) × 1/255; unset → the definition's initial permutations, seeded by position (Ares `objects.cpp:5989–6030`) |
| name | `name` → object name list after creation (only if that name slot is free) |
| at rest | the load passes force at-rest for types in 0x1CDF; otherwise `create at rest` |
| stored pose | `node orientations[0]`: used when `node count` = the render model's node count. Per node, bit n of `bit vector` → 4 shorts /32767 = rotation (i, j, k, w); bit n + node_count → 3 shorts × 15/32767 = translation; other nodes keep the model default. Node 0 is composed with the object's world matrix (Ares `objects.cpp:8130–8207`). `[tag]` B-map: 135 of 136 bipeds, 518 of 833 crates |
| light airprobe | `light airprobe name` matched to lightmap airprobes (§2.1) |

### 1.6 The placement datum *(sub-agent)*

**Header + `object data`** (`scenario_object_datum_struct`, 80 bytes at 0x04) — every type; offsets from the
element start.

| Off | Field | Engine use |
|---|---|---|
| 0x00 | `type` (palette index) | definition; NONE → not created |
| 0x02 | `name` | name list; makes the placement persistent |
| 0x04 | `placement flags` | §1.0 / §1.3. `lock type/transform/name to env. object`, `store orientations`: **no reader** (Ares enum grep; the G functions above) |
| 0x08 / 0x14 / 0x20 | `position` / `rotation` / `scale` | §1.5 |
| 0x24 | `node orientations` | §1.5 |
| 0x30 | `transform flags` (`mirrored`) | no reader (Ares grep; G never loads +0x30) |
| 0x32 | `manual bsp flags` | tool fill only (§1.7) |
| 0x34 | `light airprobe name` | §2.1 |
| 0x38 | `object id`: `unique id`, 0x3C `origin bsp index`, 0x3E `type`, 0x3F `source` (structure 0, editor 1, dynamic 2, legacy 3, sky 4, parent 5) | identity (source ≤ 1 = scenario object); matches lightmap probes (§2.1); type selects the masks |
| 0x40 | `bsp policy` | §1.4 |
| 0x42 | `editor folder` | script `object_create_folder` / `object_destroy_folder` |
| 0x44 | `parent id`: 0x46 `parent object`, 0x48 `parent marker`, 0x4C `connection marker` | §1.5 |
| 0x50 | `can attach to bsp flags` | **the** BSP test (§1.3, §1.4); filled by the tools (§1.7) |

**`permutation data`** (24 bytes at 0x54: `variant name`, `active change colors`, four `rgb_color`): biped,
vehicle, weapon, terminal, scenery, machine, control, crate, giant.

**`multiplayer data`** (`scenario_multiplayer_object_struct`, 52 bytes; vehicle, weapon, equipment, scenery,
crate) — copied only in multiplayer (and in an editor session, Ares `object_placement.cpp:531`); applied in
`object_new` only if the **definition** has a `multiplayer object` block (Ares
`objects/multiplayer_game_objects.cpp:150–215`).

| Off | Field | Engine use |
|---|---|---|
| 0x00 | `game engine symmetric placement` (ignore / symmetric / asymmetric) | §1.10 |
| 0x04 | `game engine flags` (10 bits, order in §1.10; bit 9 `target training`) | §1.10; non-empty overrides the definition's |
| 0x06 | `owner team` | the object's team designator |
| 0x08–0x0A | `spawn order`, `quota minimum`, `quota maximum` | spawn choice / quota |
| 0x0B | `spawn flags`: `unique spawn`, `not initially placed` | §1.10 |
| 0x0C / 0x0E | `spawn time`, `abandonment time` | > 0 / ≠ 0 override the definition's |
| 0x10 / 0x11 | `remapping policy` / `boundary shape` | vehicle/weapon set substitution / 1–3 override the definition's |
| 0x12 / 0x14 | `teleporter channel` / `map variant parent` | pairing / no reader found (Ares grep) |
| 0x20–0x30 | boundary sizes, `natural respawn weight` | override the definition's when non-zero |

**Per-type extras**

| Type | Fields | Engine use |
|---|---|---|
| scenery (20 @0x6C) | `Pathfinding policy` | 0 → the definition's; pathfinding flags only, G `0x1803A639C` |
| | `Lightmapping policy`, `ai spawning squad` | **no reader** (Ares grep; the engine reads the *definition's* lightmapping policy, `objects/scenery.cpp:154`). `Tag Default` on all 9,378 kit scenery placements `[tag]` |
| crate (16 @0x6C), giant (16 @0x74) | `Pathfinding policy` | flags only, G `0x1803A31DC`, `0x1803AB59C` |
| unit: biped, vehicle, giant (8 @0x6C) | `body vitality` | > 0 → body vitality |
| | `flags`: `dead` | killed silently at placement, weapons removed: a **corpse pose** (Ares `units/units.cpp:402–428`). All 136 B-map bipeds are `dead` `[tag]` |
| | `closed` (vehicle only) | plays the closed state to its last frame, G `0x18036B804` |
| weapon (8 @0x6C) | `rounds left`, `rounds loaded` | initial ammo |
| | `flags`: `initially at rest` | at rest; **if clear, z += 0.05**, G `0x18035ED7C` |
| weapon, equipment (4 @0x54) | `does accelerate` | physics flag, G `0x180383484` |
| device: machine, terminal, control (8 @0x6C) | `power group`, `position group`, `flags` | §12 |
| machine (20 @0x74) | `flags` (9), `pathfinding policy` @0x84 | §12; G `0x1803A5450` |
| control (4 @0x74) | `usable from both sides` | flag (Ares `devices/device_controls.cpp:144`; `control_place` G `0x1803B840C` is not defined as code) |
| sound scenery (28 @0x54) | sound overrides | copied; no geometry |
| terminal, effect scenery, creature | no extras read | place procs empty `[read]` Ares |

### 1.7 Who fills BSP membership: the tools' attach pass *(main author)*

`can attach to bsp flags` is not final in loose tags: B-map's inline copy has 0 on 315 automatic unnamed
crates, 50 bipeds, 47 weapons, and where it is set it often names only BSP 000 / 060 (§13.3) `[tag]`. `startup`
and `pvs bound`'s cluster lists are likewise absent (`startup` is set on nothing in the kit; with it clear every
placement simply takes the zone-set path).

The fill is in the tools: the `object_placement` game system's **slot-5 proc** — an extra callback present in
T's and S's game-system tables (name + 13 procs, 0x70 bytes per system, 93 systems; T table `0x14119E630`,
S `0x140E8E690`) and absent from G — `object_placement_attach` (string "object_placement_attach bsp %d"; T
`0x140D24590`, S `0x14095D6F0`). It runs once per BSP when the BSP is loaded (§8.1 call chain) and, the first
time a BSP is seen, calls T `0x140D27C30(scenario, bsp mask)`:

```
1. skies: for each BSP i being attached, collect the sky indices its clusters use (cluster `scenario sky index`);
   for every scenario `skies[k]`: bit i of `active on bsps` := (k is used by a cluster of BSP i)
2. every placement WITHOUT a parent (T 0x140D27620), if (mask & can_attach) != mask:
     can_attach |= position_bits(mask)                    -- below
     can_attach |= policy origin ? (1 << origin bsp index) : policy manual ? manual bsp flags : 0
3. every placement WITH a parent:
     can_attach = (own policy bits as in 2) | (parent is a sky ? skies[parent].active on bsps
                                                               : parent placement's can_attach)
position_bits (T 0x140D23F40): centre = placement matrix (position, rotation, scale; composed with the render
   model's node-0 default matrix) applied to the definition's `bounding offset`; radius = `bounding radius` x scale.
   BSP i gets its bit if centre is inside BSP i (leaf test), or else if that sphere intersects BSP i's collision.
```

So for a previewer: **an automatic placement belongs to every BSP whose volume contains its bounding-sphere
centre or whose collision its bounding sphere touches, plus its origin BSP (origin-policy types) or its manual
BSP flags; a child belongs where its parent does.** A zone set shows the placements whose mask intersects the
zone set's BSP mask.

### 1.8 Child scenarios, layers, resource tags *(game side: sub-agent; tools side: main author)*

* **No child scenarios or layers** exist in Halo 3: no such field in the scenario definition `[tag]` (every
  struct searched for "child", "layer"). "Layer" in the resource code means a per-BSP resource (below).
* `scenario resources[0]` (scenario +1132; 40 bytes): `script source[]`, `ai resources[]`,
  `new split resources[0]` (364 bytes: one tag reference per resource type, plus a per-BSP reference block for
  five types) `[tag]`.
* **The game never reads them**: none of the 22 resource group fourccs occurs as a 4-byte value in any segment
  of `halo3.dll` (binary search; control values `scnr`, `sbsp`, `scen`, `mach`, `bloc`, `mapv` do); in Ares
  `scenario_resources_block` is only a struct member (`scenario/scenario_definitions.h:295`) `[read]`.
* **The tools merge them at scenario load, and the resource wins** `[read]` T `scenario_postprocess`
  `0x140927010`, S `0x1403E8FE0` (same shape; strings "scenario '%s' resource failed to load", "'%s' referenced
  by resource '%s' that is about to be stomped over isn't empty!"):

| Step | Rule | Where |
|---|---|---|
| When | in the scenario group's postprocess, only when its mode argument is 0. The argument is bit 0 of the tag-load flags (T `tag_load` sites `0x1407BD3F3`, `0x1407BE5BD`). The resource tags themselves are loaded with flags 5 (bit 0 set), i.e. without this step. | T `0x140927010`, `0x1407B4160` |
| Types (19, table order) | scenery, bipeds, vehicles, equipment, weapons, sound_scenery, lights, devices, effect_scenery, decals, cinematics, trigger_volumes, cluster data, comment flags, creatures, structure lighting, decorators, sky_references, cubemap info. Per-BSP ("layer") references also exist for scenery, bipeds, devices, decals, decorators. | T tables `0x141638B30`, `0x141189C50`, `0x141189CA0` |
| Load | every referenced resource tag is loaded; a missing one logs "missing scenario resource" and is skipped | T `0x140815B60`, `0x140816EF0` |
| Merge | per field of the resource type: block → the scenario's block is **cleared and replaced** by the resource's; scalar (object id salts) → max of the two; data → copied; decorators → custom copy handler; layer resources are then merged the same way | T `0x1408161F0` → `0x140817000`; S `0x14041AC50` |
| After | the resource tag is unloaded and its reference index set to NONE | T `0x140816EF0` |

  So when the two copies disagree (scenery in 13 of 44 kit scenarios; guardian's cluster data: resource 26
  elements with the sbsp's checksum, inline 25 stale, §13.3), **what Sapien shows and what tool builds is the
  resource copy**. A previewer should do the same: where `new split resources[0]` names a tag that exists,
  take that type's blocks from it (remapping the resource's own `names`, `editor folders` and
  `structure references` indices, §13.3) and ignore the inline copy. *Not read*: which value the mode argument
  has for each tool command and for Guerilla (the 0 branch is the one that also derives decal and render-method
  runtime fields, which every kit tag has as zero on disk, so files saved by the editors are saved before or
  without it).

### 1.9 Structure BSP `environment objects` *(sub-agent; kit rows from §13)*

* sbsp root: `environment object palette` (+0x180, 36 bytes: `definition`, `model`), `environment objects`
  (+0x18C, 108 bytes: `name`, `rotation` quaternion, `translation`, `scale`, `palette_index`, `unique id`,
  `exported object type`, `scenario object name`).
* **They are import data; nothing is created or drawn from them.** `[read]` Ares: `environment_object` occurs
  only as struct members and in unrelated AI pathfinding references. G: none of the 29 functions reading both
  sbsp +0x18C and +0x190 steps by 0x6C, and none of the 43 `imul r, r, 6Ch` sites is in a function reading
  +0x180…+0x190 (an offset scan, not a proof; a `lea`-chain multiply would escape it).
* What they are `[tag]` B-map: 74 environment objects over 8 BSPs (guardian 0); 70 pair with a scenario
  placement on (`unique id`, `origin bsp index` = this BSP) with identical position — exactly the 70 placements
  with `source = structure` (27 scenery, 43 machines), all carrying the `lock type/transform to env. object`
  flags. Of the other 4, 3 repeat an id another BSP owns (doors on a BSP boundary) and 1 has no placement. The
  scenario placement is what is created; drawing the sbsp block too would double every door.

### 1.10 Multiplayer and Forge *(sub-agent)*

**What stands on the map**: only scenario placements. The built-in map variant
(`c_map_variant::initialize_for_scenario`, G `0x1800B8810`) reserves one slot per placement of vehicle, weapon,
equipment, scenery, crate (slot = type start + block index; ≤ 640) and fills quotas from the seven
`mv … palette` blocks (28 bytes: `name`, `display_name`, `maximum allowed`, `price per instance`); budget =
`sandbox budget`. **The `mv` palettes create nothing**: they are the Forge menu and budget. A saved variant can
remove a placement (`can_place_scenario_object`, G `0x1800BA27C`), override its multiplayer properties, drop its
parent and add objects; a shipped map has none of that.

**Filters in multiplayer** `[read]` G `0x18037867C` (= Ares `object_placement.cpp:568–739`):

1. Vehicle / weapon definitions are remapped by the game variant's sets.
2. Not Forge and `game engine symmetric placement` ≠ ignore: a symmetric game needs `symmetric`, an asymmetric
   game needs `asymmetric`. Symmetric (G `0x1800BF484`): slayer, oddball, king, sandbox always; ctf, assault,
   territories, vip by variant options; juggernaut, infection never.
3. Placement `game engine flags` & 0x3FF ≠ 0 → must contain the game's bit. Engine → bit (G `0x1800DE108`):
   ctf 0, slayer 1, oddball 2, king 3, juggernaut 4, territories 5, assault 6, vip 7, infection 8; Forge → no
   filter.
4. Grenade definitions need "grenades on map".
5. Definition `multiplayer object[0]/game engine flags` ≠ 0 → the same bit test. (Guardian's goal crates have
   placement flags 0 and are filtered by this definition test `[tag]`.)

**After creation**: the definition flag **`only visible in editor`** outside Forge → `object_set_hidden`
(G `0x180341AE8`): player spawn points and respawn zones are such scenery — **they exist but do not draw**.
`not initially placed`: the candy monitor deletes the object on its first look and spawns it after `spawn time`
(Ares `game/game_engine_candy_monitor.cpp:871–930`). A goal object's `spawned object` (flag, ball, bomb,
territory flag) is spawned by game code.

**Guardian** `[tag]`: scenery 76 = 75 spawn points / respawn zones (all `only visible in editor`) + 1
`guardian_halogram`; crates 83 = 38 goal objects with one-game engine flags in their definitions (oddball 5,
koth 4, territory 10, ctf 4, assault 5, juggernaut 5, vip 5; none `only visible in editor`) + 45 props (lifts,
holograms, vines, 20 boxes/walls), 8 placements `symmetric`, 5 `asymmetric`; weapons 20; equipment 12; no
vehicles, machines, controls or bipeds.

**A static Slayer view of guardian** = those blocks + palettes + each definition's `object/multiplayer
object[0]` (`flags`, `game engine flags`); drop: `only visible in editor`, engine flags without `slayer` (all 38
goal crates), `asymmetric` (5), `not initially placed`, `never placed`, `not automatically`.

### 1.11 What Sapien does differently *(main author)* `[read]` S

* Same walkers, same tests: S `0x14095DCA0` and `0x14095E310` require `!not automatically`, and the zone-set
  walker requires `can attach to bsp flags & mask`. **Sapien's engine-side walkers do not create
  `not automatically` placements either.** (Whether a GUI path shows them was not found: the only other
  scenario-object creators in S are the folder creator `0x1406BE6F0`, AI actor creation and pathfinding
  generation.)
* An editor predicate (S `0x1400873A0`: true while the byte at `0x142987FC8` is 0; Ares `game_in_editor()`)
  changes three things: pvs-bound placements are created by the walkers instead of by cluster activation
  (S `0x14095DCA0`, `0x14095E310`; Ares `object_placement.cpp:965, 1648`); the per-cluster pvs-bound lists are
  not built (S `0x14095EF90`); and the decorator bake is skipped at BSP load (§5.6). The only direct write to
  that byte in S is a store of 0 in the scenario-open function (`0x14009F7F3`); what sets it was not found.
* Multiplayer properties are read in an editor session as in a multiplayer game (Ares
  `object_placement.cpp:531`), and `ever_processed_structure_bsp_mask` is reset on every zone-set switch so
  persistent placements are placed again (Ares `:370`).

---

## 2. Object lighting in a level *(sub-agent)*

### 2.1 Where the lighting comes from

One lighting state per **root object** (`object_render_state`, 1240 bytes, pool of 384: `desired_lighting` plus
the current `render_info.lighting`). `object_update_cached_render_lighting` `[read]` Ares
`render/render_objects_static_lighting.cpp:821`, G `0x18028B678` ✓.

| Object | Lighting |
|---|---|
| Child (has a parent) | copy of the ultimate parent's current + desired lighting `[read]` G `0x18028B678` |
| First-person arms / weapon | the player unit's lighting, copied `[read]` Ares `render_visibility_collection.cpp:280` (not re-read in G) |
| Sky object (scenery datum flag bit 2) | its own render model `default lightprobe r/g/b` (9 terms each), dominant light computed from it, never interpolated `[read]` Ares `:1335`, G `0x18028C2C4` ✓ |
| Datum flag "uses cinematic lighting" (bit 24) | sampled SH × `sampled_lighting_scale` + cinematic SH × light scale; dominant light recomputed `[read]` Ares `cutscene/new_cinematic_sh_lighting.cpp:107`, G `0x180600B7C` |
| Everything else | `lights_prepare_for_object_static_new`, below |
| A sample never succeeded | `m_default_lightprobe_sample` SH, **zero** dominant light, shadow direction (0, 0, −1) `[read]` G `0x1802779B0` |

`lights_prepare_for_object_static_new` `[read]` Ares `objects/object_lights.cpp:178`, G `0x1803AE77C` ✓ — the
first hit wins:

```
1 model flag "model use sky lighting" (bit 3)      -> SKY only
2 model flag "model use airprobe lighting" (bit 5) -> AIRPROBES blend
3 object.air_probe_index != -1 and the scenario has a lightmap:
      low 24 bits == 0xFFFA ("all") -> AIRPROBES blend;  else -> that one airprobe
4 object.stock_probe_index != -1, scenario has a lightmap, object header flag bit 4 clear:
      scenery -> Lbsp.scenery probes[i]            (no interpolation, contrast 10)
      machine -> Lbsp.device machine probes[i].probes[0]     (if it has any)
5 RAY (2.2). Sideways rays if datum flag bit 13 or the tag flag "search cardinal direction lightmaps on
      failure"; with that flag and not flying, a failure is retried once
6 failed, result != low_resolution, and not (ray hit something and state already valid) -> AIRPROBES blend
7 failed and not (ray hit something and state already valid)                             -> SKY
8 else no new sample: the state keeps what it has
```

**MCC ≠ Ares: the probes are read from the per-BSP tag.** Ares reads `scenario_lightmap.airprobes / scenery
probes / device machine probes`. MCC reads the same three blocks of **`scenario_lightmap_bsp_data`**
(count/address at +436/+440, +448/+452, +460/+464) and stores `(bsp index << 24) | element` in the object
(`air_probe_index` +0x154, `stock_probe_index` +0x158); Ares's sentinel 30000 is 0xFFFA `[read]` G
`0x1803AE77C`, `0x18022B708`, `0x18022B8D4`. `[tag]`: every Lbsp's `scenery probes` and `device machine probes`
are whole copies of the `scenario_lightmap` blocks (dumps hash-equal, both levels); each airprobe sits in
exactly one Lbsp (§13.4).

Matching is done once, in `object_new` `[read]` Ares `objects/objects.cpp:2340`; G `0x1803426DC`:

* needs a scenario placement (found by object id) and the scenario's lightmap reference; Lbsp = the one of the
  BSP the object is in, from the per-pixel set, else the per-vertex set;
* airprobe: placement `light airprobe name` = an airprobe name in this Lbsp, else in any BSP's Lbsp; the name
  `all` → 0xFFFA;
* stock probe (only if no airprobe matched): scenery → `scenery probes[i].object id` equal to the object's
  whole id (`unique id`, `origin bsp index`, `type`, `source`); machine → `device machine probes[i].object id`.

Which objects have a stock probe `[tag]` (§13.4): guardian 76 of 76 scenery; B-map 588 of 604 scenery and 82 of
82 machines (the 16 without are the newest placements, i.e. placed after the last bake `[inferred]`). No
placement field decides it; probes exist for `not automatically` and spawn-marker scenery alike. Under
`objects\`, 82 `.model` tags set the airprobe flag and 14 the sky flag.

**AIRPROBES blend** `[read]` Ares `geometry/geometry_sampling.cpp:1312`, G `0x18022B8D4` ✓: probes whose
`manual bsp flags` intersect the zone set's BSP mask and that lie within 60 wu of the bounding centre; the 6
nearest; weight 1 / max(d, 0.01)³, normalised; weighted sum of the 27 SH terms, dominant direction
(renormalised) and intensity; contrast 10.

**SKY** `[read]` Ares `object_lights.cpp:688`, G `0x1803AF450` ✓: the sky visible from the (ultimate parent's)
cluster in the current zone set → `scenario.skies[i]` scenery → model → render model `default lightprobe`,
dominant light computed from it. Else the first sky object visible this frame (contrast 10).

**No lightmap data.** Scenario lightmap reference NONE → RAY and AIRPROBES fail → SKY → else the default probe
with no dominant light `[read]` G `0x18022C7A4`. Lightmap present but the hit BSP has none (round 1 §2.1
state 2): the same `[read]` G `0x18022BD70`. So in a level without a lightmap an object is lit by the sky
render model's default lightprobe, not by the previewer's present stand-in.

**sbsp `object fake lightprobes`** (92 bytes: object id + 84 bytes; max 2048): objects whose definition has
the "use fake lightprobe" flag store the index of the matching element at BSP load (Ares
`objects/objects.cpp:11168–11222`), but no reader of that index exists in Ares' `render`, `objects` or
`geometry` code (grep), and the block is empty in all 143 kit sbsps `[tag]`. Ignore. *(main author)*

### 2.2 The ray and the CPU lightmap sample

`lights_distant_lighting_at_point_new` `[read]` Ares `object_lights.cpp:455`, G `0x1803AEC3C` ✓. c = bounding
centre, r = max(radius, 0.05), R = max(r, 0.4), up = the object's up. Tried in order until one succeeds:

| Case | (start offset, ray vector) |
|---|---|
| sideways | from c − 0.001·v: (∓10, 0, −5), (0, ∓10, −5), (0, 0, −40), (∓10, 0, 5), (0, ∓10, 5) |
| flying (vehicle type mask 0x94, flying biped / creature) | (0, down·2R), (0, up·2R) |
| dead biped | (+Z·r, down·10R), (−0.01·v₀, −up·3R), (up·r, −up·4R) |
| scenery or biped | (−0.01·v₀, −up·3R), (up·r, −up·4R), (+Z·r, down·10R) |
| other | (+Z·r, down·10R); a vehicle with r > 2 and the scenario flag "big vehicle use center point for light sampling": +Z·0.1r |

Collision `[read]` Ares `geometry_sampling.cpp:466`, G `0x1802289E4`: structure, instanced geometry,
render-only BSPs, front faces only, invisible surfaces ignored, plus scenery / machine / giant objects, not
itself.

| The ray hits | Sample `[read]` Ares `:1526`, G `0x18022BD70` |
|---|---|
| an object with valid lighting | its current SH + dominant light (radiance-transfer-interior material + model `volume samples`: SH × clamp(sample[0]·3.545, 0.1, 1)) |
| a cluster surface | a lightmap texel; in round 1's per-vertex state: the per-vertex buffer instead |
| an instance, per-pixel | a lightmap texel through `per_instance_lightmap_texcoords` |
| an instance, per-vertex | the three vertices' probes (intensity + 4 terms), barycentric, then reconstruct |
| an instance, single probe | `Lbsp.probes[probe block index]` 9 × 3, dominant light computed |

Texel `[read]` Ares `:559`, `:1030`, `:2012`; G `0x180228CD0`, `0x18022AB88` ✓: collision surface →
`structure surface to triangle mapping` → the render triangle containing the hit → lightmap UV = barycentric
blend of the three vertices' UVs (the BSP render geometry's lightmap-UV stream, round 1 §3.3). Bitmap layer set
= `clusters[c]` / `instances[i]` `.lightprobe texture array index`. **One texel, no filtering** `[read]` G
`0x18018F3C0` → `0x180246C70`. Decode as round 1 §3.2: layers 2k, 2k+1 → `L = a0·a1·compression[2k].i`,
`rgb = ((c0 + c1 − 0.5)·2 − 1)·L`, k = 0..3 → SH terms 0..3; dominant intensity from the intensity bitmap with
`compression[8].i`.

Bounce, structure samples only `[read]` Ares `:1702`: `E = max(ravi_order_3(surface normal, SH), 0)` per
channel; add a directional light from −normal of colour `1.5 × albedo × E` (1.5 ✓ G); albedo = the surface
shader's base map at the hit UV × albedo colour (terrain: the blend-map mix of up to 4) `[read]` Ares `:2114`.

### 2.3 SH form

* 9 terms × RGB, world space, never rotated; plus `dominant_light_dir`, `dominant_light_intensity`, `contrast`.
* Lightmap samples have 4 terms. `reconstruct_quadratic_lightprobe_from_linear_and_intensity` `[read]` Ares
  `:1160`, G `0x18022B3EC` ✓: d = dominant direction; terms 4..8 ← `I_c·Y_4..8(d)`;
  `contrast = 10·(1 − Σ(I_g·Y_i(d) − g_i)² / (2Σg_i²))⁴` over i < 9 (10 if the denominator ≤ 1e-4).
* `find_dominant_light_direction` `[read]` Ares `:1137`, G `0x18022AAD8` ✓: L = 0.212656·R + 0.715158·G +
  0.0721856·B per term; `d = normalize(−L[3], −L[1], +L[2])`.
* `calculate_dominant_light_from_lightprobe` `[read]` Ares `:1220`, G `0x18022B560` ✓: the same d;
  `I_c = max(Σ Y_i(d)·c_i, 0) / max(Σ Y_i(d)², 1e-4)`; contrast as above. **Nothing is subtracted**: the SH
  keeps the dominant light; the shader does the split.
* Basis `[read]` Ares `math/spherical_harmonics.cpp:22` (the G bodies were not re-read): `Y0 = 1/(2√π)`,
  `Y1 = −√3y/(2√π)`, `Y2 = √3z/(2√π)`, `Y3 = −√3x/(2√π)`, `Y4 = √15xy/(2√π)`, `Y5 = −√15yz/(2√π)`,
  `Y6 = √5(3z² − 1)/(4√π)`, `Y7 = −√15xz/(2√π)`, `Y8 = √15(x² − y²)/(4√π)`. A directional light C from d =
  `(π/1.0625)·C·Y(d)`. `ravi_order_3(n, c) = 0.282095c0 + 0.325735(−x·c3 − y·c1 + z·c2) + 0.273137(xy·c4 −
  yz·c5 − xz·c7) + 0.078848(3z² − 1)c6 + 0.136568(x² − y²)c8`.
* Probe sources (airprobe, scenery, machine) use their stored dominant direction / intensity.
* No per-object tint or ambient scale exists. The tag inputs are the model flags (bits 3, 5) and the scenario's
  **chocolate mountain** `[read]` Ares `render/chocalate_mountain_definitions.cpp:74`, G `0x1802B7914`:
  `m = per object type settings[object type].min luminance` (MCC: a per-zone-set override tag first); if m > 0,
  `cm = sqrt(m / view render exposure)`. At draw: `lum = Σ_{i<4} 0.212656|r_i| + 0.715158|g_i| + 0.0721856|b_i|`;
  `scale = max(cm / max(lum, 0.001), 1)` applied to all ten constants; the dominant light is untouched `[read]`
  Ares `render/lighting_interface.cpp:245`, G `0x180298B50` ✓. `[tag]` guardian: one element (bipeds) 0.3;
  010_jungle 0.2.

### 2.4 Constants per draw

Set once per object context (root + children), for entry points 5..8 and 13 `[read]` Ares
`render/render_objects.cpp:1169`, G `0x1802B4B0C` → `0x180298B50`.
`calculate_and_set_ravi_constants_internal(r, g, b, scale)` `[read]` Ares `lighting_interface.cpp:292`, G
`0x180298CC4` ✓ — the same 10 vectors go to `p_lighting_constant_0..9` and `v_lighting_constant_0..9`:

| # | x, y, z, w (× scale) |
|---|---|
| 0 | r0, g0, b0, 0 |
| 1 / 2 / 3 | c3, c1, −c2, 0 for c = r / g / b |
| 4 / 5 / 6 | −c4, c5, c7, 0 |
| 7 / 8 / 9 | −c8, c8, −√3·c6, +√3·c6 |

`set_object_dominant_light_direction_and_intensity` `[read]` Ares `:325`, G `0x180298F68` ✓:
`k_ps_dominant_light_direction` (register 11) = (dir, 1); `k_ps_dominant_light_intensity` (13) = (rgb, 1).
Register 11 doubles as `k_ps_constant_shadow_alpha` in shadow apply. There is no antishadow, ambient-scale or
analytical-light constant for objects; vertex shaders derive the analytical direction as
`−normalize(v_lc1.xyz + v_lc2.xyz + v_lc3.xyz)` `[read]` HLSL.

### 2.5 Update and interpolation

`object_refresh_lighting(state, object, screen_pixels)` `[read]` Ares `:1313`, G `0x18028C2C4` ✓ (asm). Runs
when the object is collected, once per frame. Counters are **frames**.

```
invalid = !valid_lighting || !valid_sample_has_been_made
moved   = |centre - refresh_sample_position| > max(0.05, max(0.2/frames_since_refresh, 0.05) * radius)
          && frames_since_refresh > 2
refresh = invalid || moved
if valid, drawn last frame, speed < 0.0001, no cinematic-visibility flag: no refresh, snap
if refresh, drawn within the last frame, and refreshed before: only when frames_since_refresh >
     2 (pixels > 400) | 5 (> 200) | 8 (> 100) | 15 (> 50) | 45 (> 10) | 60    [pixels = sphere diameter on screen]
on refresh: desired = lights_prepare...; refresh_sample_position = centre;
     desired.shadow_direction = normalize(-dominant_dir), or (0,0,-1) if |dominant_dir| < 0.01
snap when: invalid, or not drawn last frame, or sample.needs_interpolation == false
else per frame: s = clamp((speed - 0.15)/29.85, 0, 1) / (radius > 0.0001 ? radius : 1)
     s = clamp(s, 0, 1) * 0.2 * game speed * film playback speed;  s = min(max(s, 0.08), 1)
     SH per channel: lerp by s of the SH divided by its 9-term length; the length blended in log space
        (plain average if the logs differ by >= 5);  contrast, dominant intensity: lerp s
     dominant dir, and shadow_direction at 0.1*s: rotate toward the target by angle*s
     done when sum|current - desired| < 0.05 * (sum of the three target lengths)
always: shadow_direction.k = -|k|, at most -0.1
```

A static preview needs only the first sample (snap); an object that does not move never refreshes.

### 2.6 Entry point and PRT

The lit pass asks for entry point 8 `[read]` Ares `render_objects.cpp:1041`, G `0x1802B47D8`;
`render_mesh_part_default` resolves it per mesh `[read]` Ares `render/render_mesh.cpp:534`, G `0x18028EB94` ✓:

```
mesh flag "mesh has vertex color" (bit 0)                     -> 14 per-vertex-colour lighting
else throttle flag "disable object PRT" (bit 1) set, not in a cinematic, not reading a terminal -> 5 static_sh
else by mesh "PRT vertex type": 0 -> 5 static_sh, 1 -> 6 static_prt_ambient, 2 -> 7 linear, 3 -> 8 quadratic
```

* Render-model **instances** (the `instance mesh index` mesh) always turn 8 into 5 `[read]` Ares `:1611`, G
  `0x1802B5820`. Transparent parts and widgets ask for 5.
* The throttle flag is in the scenario's `performance throttles` element for the window count; `[tag]`
  default: on for 3–4 windows only. MCC also sets it at the lowest lighting video setting `[read]` G
  `0x1800D862C`.
* PRT changes **no CPU constant**: the PRT stream (mesh vertex buffer slot 3) feeds the vertex shader, which
  builds `prt_ravi_diff` from `v_lighting_constant_0..3`; `static_sh` uses `(1, 0, 1, N·dominant_dir)`.
* `[tag]` masterchief: Quadratic; warthog, grunt: Linear; crate_packing: Ambient.
* **No object draws with `static_per_pixel` / `static_per_vertex`.** Scenery has a `lightmap_object_index`
  (datum +0x164), but `scenery_new` (G `0x1803A6470`) and the stub at `0x1803A6364` write −1, as Ares's
  `scenery_get_lightmap_object_index` returns NONE (`objects/scenery.cpp:592`) `[read]`. The scenery
  lightmapping policy survives only as lightmapper output — an entry in `scenery probes` (rule 4) — drawn
  through `static_sh` / PRT.

---

## 3. Object shadows (round 1 stage 5) *(sub-agent)*

`c_lightmap_shadows_view::render` `[read]` Ares `render/render_lightmap_shadows.cpp:1313`, G `0x1802A05F4` ✓.

**Who casts** — `render_object_has_lightmap_shadow` `[read]` Ares `render_objects_static_lighting.cpp:645`, G
`0x18028B22C` ✓:

```
datum "shadowless" (bit 16) or the tag flag "does not cast shadow" -> no
object `lightmap shadow mode`: default -> biped, vehicle, weapon;  never -> no;
                               always / blur -> every type except equipment, projectile, sound_scenery
```

plus: a root object, not hidden, `shadow_alpha > 0`, throttle `max shadow casting objects` > 0, in view (an
off-screen caster is kept while its 3× radius sphere and its shadow box are in view).

**Shadow alpha** `[read]` Ares `visibility/visibility_render_objects.cpp:299`,
`render_objects_static_lighting.cpp:709`; G `0x18020B868`, `0x18028B2C0` ✓:

* `sd = lod_distance × shadow_fade_distance_scale`: 1 up to the model's `reduce to L1`, linear to 0 over
  `7 × bounding radius`, ≤ 0.03 → 0;
* × `(clamp(contrast, 2, 8) − 2) / 6` — flat lighting casts no shadow;
* dead unwatched biped: × clamp(1 − (seconds dead − 2), 0, 1); camo: × (1 − camo);
* `shadow_fade_distance_scale` per frame: casters > 2 × max → × 1.1; > max → × 1.01; < max − 1 →
  `0.99s + 0.01`; ≥ 1; frozen in cinematics. There is no hard cap: over the limit, the range shrinks.

`[tag]` default throttles: 1 window max 5 casters, `shadow quality lod` 0.7; 2+ windows 0 (off). MCC's shadow
video setting multiplies both by 0.5 / 1 / 3 (lod ≤ 1) `[read]` G `0x1800D862C`.

**Direction**: the root's `shadow_direction` (§2.5): opposite the dominant light, forced downward (k ≤ −0.1);
(0, 0, −1) without valid lighting.

**Box and projection** `[read]` Ares `:266`, `:431`; G `0x18029E0DC`, `0x18029E678` ✓. c, r = the root's
bounding sphere; f = the normalised direction. Over the root and all descendants:
`Rp = max(axial offset + radius)`, `Rf = max(perpendicular offset + radius)`, both ≥ r.

* box: from `c − f·Rp`, length `3Rp + max(|f.x|, |f.y|)` along f, cross-section about `2Rf`;
* camera: orthographic along f from `box centre − f·length`, near = length / 2, far = 3·length / 2.

**Resolution** `[read]` Ares `:512`, G `0x18029E848` (asm): `res = pixels(sphere diameter, r·scale) × shadow
quality lod / 512`; map side = clamp(int(512·res), 16, 512) inside a 512² target (`k_shadow_resolution` 512,
constant in MCC).

| res | Explicit shader (MCC id) | Filter |
|---|---|---|
| cinematic / screenshot | `shadow_apply_fancy` (78) | 4×4 |
| ≥ 1.0 | `shadow_apply_bilinear` (77) | 3×3 block, bilinear edges |
| > 0.18 | `shadow_apply_faster` (79) | 2×2 |
| else | `shadow_apply_point` (76) | 1 tap |

**Generate**: the caster hierarchy only, entry point `shadow_generate` (10), shadow-casting parts, camo treated
as opaque, colour writes off, slope bias 1.414, depth bias 0.003 (z-buffer mode 3, G `0x180277F90`); the pixel
shader clips alpha < 0.5.

**Apply** (screen space; the object-space path is debug-only):

1. `shadow_geometry` (52): the box as an octagonal prism, stencil only: back faces set 64 where they fail
   depth, front faces clear where they fail → 64 marks the pixels **inside** the box. The test is "== 64" on
   all 8 bits, so pixels tagged first-person (bit 7) never receive.
2. the apply shader over the same prism, depth test off, stencil 64 (cleared as drawn), blended into the
   lighting accumulation target. Samplers: 0 depth, 1 shadow map, 2 normal buffer (point, clamp).

| Constant `[read]` Ares `:660–790` | Value |
|---|---|
| `p_lighting_constant_0..2` | camera-view position → shadow uv (× map side / 512) and depth along the box |
| `_3..4`; `_6`; `_7` | fog inscatter slope, offset; 1/w, 1/h, 0.5/w, 0.5/h; pixel → clip xy |
| `_8` | depth linearise scale, bias; √2 / map side; −pixel size scale |
| `_9` | −(shadow view `up` axis): the direction the normal is compared with |
| `k_ps_constant_shadow_alpha` | alpha/255 × 4 |

Shader (HLSL `shadow_apply_hlsl`): `falloff = saturate(2z − 1)²` (z = 0..1 along the box);
`darkness = alpha·(1 − falloff²)·saturate(N·dir)`; `darken = saturate(1.01 − darkness + pc·darkness)²`;
output rgb = inscatter × exposure, a = darken. The result is a grey darkening that fades in the far half of the
box and on surfaces turned away; structure and objects receive alike, the caster included.

**Blur mode** (`lightmap shadow mode` = blur, the object has a model): `render_ambient` `[read]` Ares `:880`, G
`0x18029F4E4`: no shadow map; the box × 2; the caster's own pixels removed from the stencil; `shadow_apply`
(53) `albedo` entry with up to 20 capsules from the model's `occlusion spheres` (two markers + radius);
`darkness = alpha·saturate(0.6 + 0.4·N·dir)`.

**First person**: the player's unit, alpha `1 − camo`, res 1.0, unless throttle flag bit 2 `[read]` Ares
`:1279`, G `0x1802A0504`. **Dynamic lights** use the same `c_object_renderer::render_shadows_generate`
(G `0x1802B485C`) from the light's view (§7.3).

**MCC changes**: throttle flag bit 3 "shadow transparency" (all eligible objects and crates cast; dead-body
fade and adaptive range off) — set in **no** kit tag (22 tags × 4 elements); caster count and quality follow
the video setting.

---

## 4. Cubemaps *(main author; carry-over from round 1 E.2, §11 rows 9–10, §13 q1)*

Storage, binding, the shader and the object rule are in round 1 E.2 and stand. This section settles who
computes what.

| Thing | Who computes it | Rule | Evidence |
|---|---|---|---|
| Cubemap bitmaps | the tool's cubemap generator (needs Direct3D) | one `bitm` per BSP, `<scenario>_<bsp>_cubemaps`, referenced by scenario `structure bsps[].cubemap bitmap group reference`; images `cubemap_%04d_%02d` in the order of the scenario cubemaps that fall in that BSP | `[read]` T `0x14023BD30` (strings); `[tag]` guardian 26 = 26; B-map 192 = 25+19+29+16+8+21+64+10 (§13.6) |
| Cluster `cluster cubemaps[]` | **tools at BSP load** (T `0x140AB84B0`, S `0x14065B040`, both called from the BSP-load wrapper T `0x140938160` / S `0x14045DE90`, unconditionally). Not the game (empty stub, round 1). | round 1 §11 row 9, re-read and unchanged. Entry (16 bytes) = `cubemap position` (12) + `scenario cubemap index` (short @12) + `cubemap bitmap index` (short @14). Runs only when the scenario has cubemaps; clears all lists first; clusters left empty get the nearest *assigned* cubemap to the centre of their bounds (0,0,0 when a bound is ≥ 1.8e19). | `[read]` T, S |
| Instance `cubemap 0 bitmap index` | **the structure importer, when the BSP is imported** — not the cache build, not the BSP load | below | `[read]` T `0x14017A0E0`, `0x14017D060`, `0x140185B20` |
| Instance `cubemap 1 bitmap index`, `cubemap blend factor` | nobody | never written (the importer leaves 0) and never read by the renderer (round 1 §2.4) | `[read]` T `0x140185B20`; `[tag]` 0 non-zero `cubemap 1` values in 143 sbsps |
| Object's pair + blend | the game, per object, at each lighting refresh | round 1 E.2.2: nearest entry of the list of the cluster holding the bounding-sphere centre, 10 % hysteresis, blend advanced by `interpolation_speed × 0.5` | round 1 (Ares + G `sub_1802B6BC8`) |

**Instance rule** (importer, per instanced-geometry instance; needs the scenario at import time):

```
base    = sum of bitmaps.count of the `cubemap bitmap group reference` of every scenario structure-BSP
          reference BEFORE this BSP (the walk stops at the first reference whose sbsp is the one being imported)
centre  = centre of the world-space bounding box of the instance definition's vertices under the instance matrix
nearest = index of the scenario `cubemaps[]` element nearest to centre (squared distance, first wins, ALL cubemaps)
index   = max(nearest - base, 0)                 (no scenario cubemaps -> nearest = -1 -> 0)
if the instance name contains "~ci":  index = atoi(text after "~ci")
```

Kit `[tag]` (find over all 143 sbsps): non-zero `cubemap 0 bitmap index` only in `s3d_waterfall` (1,454
instances), `s3d_turf` (1,306) and `s3d_edge` (454) — the three maps imported with cubemaps present. Every
other kit sbsp has 0 on every instance, and since the renderer binds image *index* of the BSP's cubemap bitmap
for both slots (round 1 §2.4), **instanced geometry on those maps reflects cubemap image 0 of its BSP**. That
is the engine's behaviour with these tags; a previewer must not "improve" it by picking a nearer cubemap
(this replaces round 1 §11 row 10's inferred rule).

For a previewer: build the cluster lists with round 1 §11 row 9 (or read them when a cache-built tag is
loaded); use the instance field as stored; objects per round 1 E.2.2 with blend = 1 for a static view.

---

## 5. Decorators in a level *(sub-agent; 5.6 by the main author)*

Pipeline: scenario placements → (BSP load) groups + instance buffers → (BSP activation) light in place → sort
by mesh → draw. G holds only the draw; the bake and the lighting were read in T.

### 5.1 Authored data

Scenario `decorators[0]` (132 bytes) `[tag]`; offsets `[read]` T `0x140935DF0`:

| Off | Field | Guardian / use |
|---|---|---|
| 0 | `brush` (52) | editor state, not baked |
| 52 / 56 | `decorator count`, `current bsp count` | 6548 / 6506; editor |
| 60–107 | `global offset`, `global x/y/z` | 0, identity; applied to every position |
| 108 | `palette[]` (36) | empty; brush |
| 120 | `sets[]` (28): `dctr` reference +0, `placements[]` +16 | guardian 4 sets (010_jungle 34 sets / 89,562 placements; riverworld 11 / 25,971; B-map 31 / 19,872) |

Placement (80 bytes):

| Off | Field | Guardian set 0 #0 | Bake use |
|---|---|---|---|
| 0 | `position` | 8.900, −11.986, 22.349 | yes |
| 12 | `type index` u8 | 0 | index into the `dctr`'s `decorator types` |
| 13 | `motion scale` u8 | 36 | raw → instance byte 6 |
| 14 | `ground tint` u8 | 101 | /255 = mix toward the ground albedo |
| 15 | `flags` | 0 | bit 0 hidden in the edit draw; bit 1 set by the bake (transform applied) |
| 16 | `rotation` quaternion ijkw, unit | −0.687, −0.172, 0.693, 0.133 | yes |
| 32 | `scale` | 0.9896 | yes |
| 36 | `tint color` linear rgb | 0.243, 0.439, 0.263 | yes |
| 48 / 60 | `original point` / `original normal` | position / surface normal | the bake stores the authored position (+48) and scale (+60) here |
| 72 | `editor bound to bsp` | −1 | edit-draw filter |
| 73–79 | `runtime bsp index`, `cluster index`, `cluster decorator set index`, `block x`, `block y` | −1, −1, −1, 0, 0 | **written** by the bake: BSP, cluster, group index, grid column, row |

`decorator_set` (128 bytes) `[tag]`; offsets `[read]` G, T:

| Off | Field | Read by |
|---|---|---|
| 0x00 | `render model` | draw, bake |
| 0x10 / 0x1C | `render model instance names[]`, valid count | = the render model's `instance placements`, same order (T `0x140C4BAB0`); the sort uses the count |
| 0x20 | `texture` | sampler 0, wrap, bilinear |
| 0x30 | `render flags`: b0 two sided, b1 dont sample light through geometry, b2 don't render on low settings (newer layouts) | b0 cull; b1 bake; b2 not read by the draw |
| 0x31 | `render shader` 0..5 | explicit shader; 3 changes the bake |
| 0x32 | `light sampling pattern` 0 ground, 1 hanging | bake |
| 0x34 | `translucency A, B, C`, `translucency` | VS constant, **unused by the shipped HLSL** (`simple_lights_fx:169`, lobe commented out) |
| 0x44 | `wavelength X, Y`, `wave speed`, `wave frequency` | `wave_flow` (wavy) |
| 0x54 | `shaded dark`, `shaded bright` | PS `contrast.xy` (shaded) |
| 0x64 / 0x68 / 0x6C | `start fade`, `end fade`, `early cull` | draw |
| 0x70 | `cull block size` | bake grid cell |
| 0x74 | `decorator types[]` (92), +4 `mesh` | bake; the rest are brush ranges |

Kit (238 sets): shader 1 × 102, 0 × 72, 5 × 39, 3 × 10; hanging × 9; b1 × 9. Guardian fern: two sided, shaded,
ground, dark 0.5, bright 1, fade 12 → 14, early cull 0.1, block 4.

Render model `[tag]` (`hanging_vines`): one mesh (`instance mesh index`), `mesh is unindexed`, vertex type
`decorator`, strip; **one subpart per instance placement, all with the same `index count`** (6 × 254). Kit
instance placements: scale 1, position 0. Compression-info floats 1..6 = x0, x1, y0, y1, z0, z1.

### 5.2 Runtime data (empty in every kit sbsp)

| Block | Layout `[read]` T, G |
|---|---|
| sbsp `decorator sets[]` (+0x1CC) | `dctr` reference; one per scenario set with ≥ 1 placement in this BSP, in scenario order |
| sbsp `decorator instance buffer` (+0x1D8) | vertex buffers, declaration 20 `decorator_instance`, stride 16; **one per (BSP, set)**, ≤ 255 |
| cluster `decorator groups[]` (+0xE8, 60 bytes) | +0 u16 count · +2 u8 sbsp set index · +3 u8 buffer index · +4 i32 byte offset · +8 bounds min · +0x14 sphere radius · +0x18 bounds scale = max(extent, 1e-4)/65535 · +0x24 sphere centre · +0x30 `model start index[]` u16 |

Instance, 16 bytes `[read]` T `0x140934AD0`; HLSL `decorators_hlsl`:

| Bytes | Content | Encoding |
|---|---|---|
| 0–5 | position u16 × 3 | `trunc(clamp((p − min)/scale, 0, 65534))` against the **group's** bounds |
| 6 | motion | the placement byte, raw; shader `/256`. Shader 3: sun visibility × 255 (5.3) |
| 7 | mesh index | `decorator types[type index].mesh`, **not** the type index |
| 8–11 | quaternion ijkw | `floor(q·√(clamp(scale, −2, 2)/2)·127 + 0.5)` clamped ± 127, **+ 127** on PC (T `dword_1416904CC = 1`). Shader `b/255·2 − 1`; `|q|² = scale/2`, undone by vertex compression × 2 |
| 12–15 | colour | unlit: `trunc(linear_to_srgb(tint)·255)`, `ground tint`. Lit: RGBE (5.3); shader `rgb/255 · 2^(a/4 − 31.75)` |

Mesh ranges `[read]` T `0x140C4C150`: when the valid count > 1, each group's instances are sorted by byte 7
(introsort, unstable) and `model start index` gets `valid count − 1` entries; entry j = the first instance
with mesh index > j.

### 5.3 The tool bake `[read]` T

Chain: BSP load (§8.1) → T `0x140938160` → `0x140935DF0(sbsp, bsp index, scenario)`; it returns at once
without a D3D device (T `0x140C5A1D0`). Later the game system "s_decorator_lightmap_sampler" (T entry
`0x1411A0D20`) `initialize_for_new_structure_bsp(mask)` = T `0x140C4AE70` → per BSP `0x140C4BE80` (light),
`0x140C4C150` (sort).

**Per placement** (per set, scenario order):

1. Skip the set if the `dctr` or its render model is missing; skip the placement if `type index ≥
   types.count` or `types[t].mesh` is not a valid instance placement.
2. T `0x140AB7CB0`: `P = global_offset + [gx gy gz]·(position + rot(q, instance.position))`;
   `scale = clamp(scale·instance.scale, 0.001, 2)`. The instance placement's rotation is ignored.
3. Leaf = BSP point test (T `0x140805720`); if none, retry at `P + rot(q, (0,0,1))·0.05k`, k = 1..4; still
   none → dropped. Cluster = sbsp `leaves[leaf]`.
4. Already owned by an earlier BSP b and this BSP's `cloned bsp flags` lacks bit b → skipped.

**Grouping** (per set, per cluster), `S = clamp(cull block size, 3, 100)`:

* x: `nx = clamp(ceil(extent_x/S), 1, 10)`, cell = max(extent_x/nx, 1e-4), column = clamp(floor((x − xmin)/cell), 0, nx − 1);
* y the same inside each column's own y range; z the same inside each (column, row)'s z range;
* group = (column, row, layer), ≤ 1000 per set per cluster, created in order of the first placement met;
  extents are of positions only;
* sphere: `R` = length of the per-axis max |bound| of the model's compression box. Of the extreme-x and
  extreme-y placement pairs (radii `R·scale`) take the larger span: radius = (len + ra + rb)/2, centre =
  a + (b − a)·((rb − ra)/max(len, 1e-4) + 0.5). Then per placement: `reach = R·scale + dist`; if larger,
  radius = (radius + reach)/2 and the centre moves toward it;
* offsets: clusters ascending, groups in creation order, 16 × count, in the set's buffer; instances in scenario
  order until the sort;
* at the end every cluster's `decorators are lit` (flags bit 4) is **cleared**.

**Lighting driver** T `0x140C4BE80`: per cluster without `decorators are lit`: sun =
`get_sun_constants_from_sky(cluster.scenario sky index)` (round 1 §3.7); each instance is lit in place;
failures are **removed** (count reduced, warning); then the flag is **set**. `lit = lightmap data loaded for
the BSP && light_decorators (default 1)`; otherwise light = 1 and the instance keeps its tint only.

**Per instance** T `0x140C4AF00`. Decoded from the instance: P, q̂, `s = |q|²` (scale), tint =
srgb_to_linear(rgb), `g = byte15/255`. Model box B (compression bounds), extents d, `r = |d|/2`.

1. **10 rays** by `light sampling pattern` (start as a fraction of B; direction; length L), decorator space:
   * ground (T `0x141348120`): (.5,.5,.9)↓2.8 · (.5,.5,.1)↑2 · (.5,.1,.5)+y 2 · (.5,.9,.5)−y 2 · (.1,.5,.5)+x 2 ·
     (.9,.5,.5)−x 2 · (.9,.5,.9)↓2.8 · (.1,.5,.9)↓2.8 · (.5,.9,.9)↓2.8 · (.5,.1,.9)↓2.8
   * hanging (T `0x141348240`): (.1,.5,.9)(1,0,−.1)1.5 · (.9,.5,.9)(−1,0,−.1)1.5 · (.5,.1,.9)(0,1,−.1)1.5 ·
     (.5,.9,.9)(0,−1,−.1)1.5 · (.1,.1,.8)(.7,.7,.3)1.5 · (.9,.9,.8)(−.7,−.7,.3)1.5 · (.1,.9,.8)(.7,−.7,.3)1.5 ·
     (.9,.1,.8)(−.7,.7,.1)1.5 · (.5,.5,.7)↑1 · (.5,.5,.9)↓2
   * origin = `P + rot(q̂, Bmin + d·start)·s`; vector = `rot(q̂, dir)·r·L·s`.
2. Each ray: T `0x140989F30` = structure collision ray, the lightmap SH at the hit (per-pixel Lbsp, or
   per-vertex), **plus a bounce lobe** toward −normal of strength `1.5·albedo·E(normal)` — the same sampler as
   §2.2. It returns the hit point, SH per channel, albedo (the hit material's base map, terrain-blend aware, T
   `0x14098B740`) and normal. With flag b1: first cast centre → origin and use that hit if any. No hit → no
   contribution.
3. `w = 1/(|hit − P| + max(0.3·r, 1e-4))`; accumulate `SH·w` (9 coefficients), `albedo·w`, `normal·w`, `Σw`.
   `Σw = 0` → fail.
4. `n̂ = normalize(Σ normal·w)`; `light_c = max(0, E_c(n̂)·k/Σw)`; `E` = `ravi_order_3` of §2.3 (T `0x140984AD0`).
5. Shader 3 only: `v = clamp(5·min_c(max(0, E_c(sun dir)/Σw)/max(sun_c, 1e-4)), 0, 1)`; `k = 1 − 0.75v`;
   byte 6 = `trunc(255v)` (the VS adds `byte6/256 · sun_color · N·L`). Else `k = 1`.
6. `colour = (mean albedo·g + tint·(1 − g))·light`.
7. RGBE: `m = max(rgb)`; `m ≤ 1e-32` → zeros; else `E = floor(4·log2 m) + 1`, rgb =
   `trunc(clamp(c·255/2^(E/4), 0, 255))`, a = `clamp(E + 127, 0, 255)`.

### 5.4 The draw (Ares `render/render_structure.cpp:672–874`; G `0x18027F8B4`, asm)

| Item | Rule | Evidence |
|---|---|---|
| Stage | first draw of the albedo stage; exposure constants; simple lights to the VS (`count = (n, 0, 5, 0)`, 40 vectors); blend opaque | Ares `render_player_view.cpp:1251–1277` |
| Gate | throttle `decorator_fade_distance_scale ≠ 0` (1, 0.8, 0.3, 0 for 1–4 windows). No `g_render_decorators` test in MCC | G; Ares `throttles.cpp:71` |
| State | z write; stencil mode `decorators`: always, replace, ref 32, write mask 32 (decals test ≠ 32, §6.4); cull off if two sided else cw; DX11 PS `clip(tex.a·fade − 0.3)`, no alpha-to-coverage | G `0x180278160`; HLSL |
| Wind | scenario `structure bsps[camera bsp].wind`, else the globals default; constants as round 1 E.4 | G |
| Loop | the camera region's visible clusters, skipping an entry equal to the previous | G |
| Per cluster | sky = the zone set's visible sky index for the cluster; ≠ −1 → `sun_direction` 0x170000, `sun_color` 0x170001 | G |
| Fade | `f = throttle/fov_scale × res`; **`res = max(width/1280, height/720)` under `decorator_res_scaled` (default 1): MCC only, absent from Ares** (1.5 at 1080p). `start = f·start fade`, `end = f·end fade`; `LOD_constants = (0.7/(start − end), 1 − start·x)`; per instance alpha = saturate(dist·x + y); ≤ 0.3 → the vertex is collapsed | G; HLSL `decorators_hlsl:172–186` |
| Cull | `dist(camera, centre) > (1 − early cull)(end + radius)` or `!visibility_region_test_sphere` | G |
| Shader | explicit 47 default, 70 no_wind, 71 static, 72 sun, 73 wavy, 82 shaded by `render shader`; vertex type 15 | G table `0x180802F68` |
| Set constants | 0x160003 LOD, 0x160004 translucency, 0x160005 wave_flow, PS 0x190000 contrast | G |
| Streams | A = render model vertex buffer 0 (`decorator_vertex`), compression × **2.0**; B = the instance buffer at the group's byte offset | G; Ares `vertex_definitions.cpp:251–292` |
| Group constants | 0x160000 two vectors from group +8 (offset, scale); 0x160002 `instance_data.x = N` = subpart 0's index count | G |
| Draw | `DrawInstanced(N, count, start vertex, start instance)`, strip, **unindexed hardware instancing**. No `model start index` → (0, 0). Else mesh 0: `msi[0]` instances; mesh t: start vertex `t·N`, instances `msi[t−1]..msi[t]`; last: `msi[n−1]..count` | G `0x1802A3658` |

There are no LOD meshes: fade only.

### 5.5 Without the bake; Baboon mismatches

* **An editor draw exists** `[read]` T `0x140C84D30` (branch on a "render decorators for editing" flag, T
  `byte_1597E4424`, which T never writes): straight from scenario placements with explicit shader **90
  `decorator_edit`**, opaque, no stencil mode; the sets in a set bitfield; placements with flags b0 clear,
  `editor bound to bsp` −1 or the edited BSP, within a radius² (64) of a selection point. Per placement: PS
  0x2E0000 = (tint, 1); VS 0x180000 = (world position, scale) from T `0x140AB8380`; VS 0x180001 = the authored
  quaternion; compression × **1.0**; one strip from `subparts[types[t].mesh]`. Unlit: `albedo·tint·exposure` +
  a selection disc (PS 0x2E0001, 0x2E0003).
* **Minimum faithful rebuild**: (1) `[read]` 5.3 per-placement steps 1–2; (2) `[read]` cluster by leaf test
  with the up-nudges — `[inferred]` a previewer may grid the whole BSP instead, since grouping only affects
  quantisation and culling; (3) `[read]` 5.3 bounds, 5.2 encoding, sort by mesh index, per-mesh ranges;
  (4) `[read]` light = the 10-ray gather — `[inferred]` a cheaper stand-in is one downward ray (ground row 0)
  then steps 4–7; with no lightmap, tint only, as the tool does `[read]`; (5) `[read]` draw as 5.4, choosing
  `res` explicitly.

| Baboon today (`decorators/instances.rs`, `gpu.rs`) | Engine |
|---|---|
| byte 7 = `type_index` | `types[type].mesh`; ranges per mesh |
| position rounded, clamp 65535 | truncated, clamp 65534, scale floor 1e-4 |
| quaternion `round((c + 1)·127.5)` | `round(c·127) + 127` |
| scale clamp [0, 2] | × instance scale, [0.001, 2] |
| motion = float·255 | raw byte; sun visibility for shader 3 |
| light = probe toward the dominant light, `GROUND` constant | irradiance along the mean hit normal; hit material albedo; tint through 8-bit sRGB |
| RGBE `ceil`, rounded | `floor + 1`, truncated |
| fade scale 1 | × `res` in MCC |

### 5.6 What Sapien does *(main author)* `[read]` S

The BSP-load wrapper in S (`0x14045DE90`) is the same as T's: `if (!editor predicate) bake decorators;` then
the cubemap builder. With the editor predicate true (§1.11) **Sapien does not bake decorators at BSP load**,
and S carries the "decorators edit" explicit shader (string referenced from its shader table,
`0x14160DEE0`), the `structure_bsp_light_decorators_from_scenario` routine (S `0x1407F2B90`) and the
`s_decorator_lightmap_sampler` game system (slot-5 proc S `0x1407F1170`). Whether an ordinary Sapien session
draws all decorators through the edit path, or bakes them through another caller, was not traced (§14).

---

## 6. Decals *(main author; carry-over from round 1 E.1, §11 rows 11–12, §13 q2)*

Round 1 E.1 (storage, when a placement becomes a decal, geometry generation, the two passes, shader and
constants) stands. This section adds the two builders and the render state.

### 6.1 Scenario → sbsp `runtime decals` `[read]` T `0x140ADB9C0` (S `0x140438740`)

It is the `c_decal_system` game system's slot-5 proc (§1.7, §8.1): run by the tools once per BSP at BSP load.

```
every cluster: runtime first decal index = -1, runtime decal count = 0;  sbsp runtime decals cleared
scenario decals[] are qsort-ed IN PLACE by the cluster their test point falls in (comparator T 0x140ADF340,
   assert string "sort_structure_bsp")
for each scenario decal, in that order:
   skip if palette index == NONE or the palette entry's `decs` reference is unset
   M = matrix from the rotation quaternion;  p = position + 0.1 * M.up            <- test point
   leaf = BSP point query(p);  cluster = sbsp leaves[leaf];  outside this BSP -> skipped
   append {palette index, rotation, position := p, scale};   cluster range (first, count) updated
then the palette entries this BSP uses are registered as resources
```

Two things follow. (1) The origin the game sees (round 1 E.1.2: ray from `origin − 0.01·forward` along
`forward = −M.up`, 1.0 wu long) is the authored position **moved 0.1 wu against the projection direction**, so
the ray starts 0.11 wu "above" the authored point; a rebuild from scenario decals must apply the same offset or
decals authored on or slightly inside a surface are lost. (2) A decal belongs to the BSP that contains that
point; decals outside every loaded BSP do not exist.

### 6.2 Per-decal runtime fields `[read]` T `c_decal_definition` block postprocess `0x140A87A20` (S `0x1405C8480`)

Offsets in the 116-byte `decals[]` element: flags +4, render method +8, `radius` +72, `decay time` +80,
`lifespan` +88, `clamp angle` +96, `cull angle` +100 (both stored in degrees as plain reals), `runtime pass`
+104, `runtime specular_multiplier` +108, `runtime bitmap aspect` +112. The derivation runs when the
postprocess mode argument is 0 (§1.8), after the embedded render method's own postprocess.

| Field | Rule |
|---|---|
| `cull angle` | max(cull angle, 1.0) |
| `clamp angle` | min(clamp angle, 89.0), then min(clamp angle, cull angle). (New-block defaults 75 / 90 at T `0x14176B9E4/E8`.) |
| `radius`, `lifespan`, `decay time` | max ≥ min; then `radius.max ≤ 0` → (0.1, 0.1); `lifespan.max ≤ 0` → (0.0001, 0.0001); `decay.max ≤ 0` → (0.0001, 0.0001) |
| `runtime pass` | 1 iff option `render_pass` is exactly `post_lighting`, else 0 |
| flags bit 0 (specular modulate) | option `specular` is `modulate`; then `runtime specular_multiplier` = clamp(the real parameter `specular_multiplier`, 0, 1) when it can be queried |
| flags bit 1 (bump modulate) | option `bump_mapping` is exactly **`standard`** — `standard_mask` does **not** set it (round 1 E.1.6 inferred "≠ leave") |
| base map | the postprocess's queryable property 6 (`alpha map`), else 1 (`albedo base map 0`) (Ares `render_methods/render_method_definitions.h:312`) |
| flags bit 2 (has sprite) | that bitmap has `manual_sequences` or `sequences` |
| `runtime bitmap aspect` | `bitmaps[0].width / bitmaps[0].height`; bitmap not found → 1.0 and a warning |
| flags bit 3 | option `blend_mode` is `additive`, `add_src_times_srcalpha` or `add_src_times_dstalpha` |

`is_option` compares option names exactly (T `0x140C53BD0`). The system-level fields are round 1 §11 row 12
(`runtime max radius`; `distance fade range` (0, 0) → (10, 15)).

### 6.3 Draw state *(closes round 1 E.8.4)* `[read]` Ares `rasterizer/rasterizer_states.cpp:660–800`, `rasterizer.h:207–240`

| State | Value |
|---|---|
| z-buffer mode `decals` (6) | depth test on, depth write off, the frame's normal compare; depth bias: slope **−0.5**, constant **−0.000005** (both × −1 when the floating-point reversed depth buffer is in use) |
| stencil mode `decals` (10) | test `NOT_EQUAL` against ref 32 with read mask 32, no writes: **a decal is rejected wherever a decorator wrote stencil bit 32** |
| the rest | round 1 E.1.5 (cull off, blend from the render method, per-pass colour-write masks) |

The two bias constants were not found by value in G (aligned float search for −0.000005: no hit), so their
MCC values are `[read]` Ares only (§14).

---

## 7. Lights *(sub-agent; the marker-light rule was also read by the main author)*

### 7.1 Where runtime lights come from

| Source | Created by | Rule |
|---|---|---|
| scenario `light volumes[]` + palette (code: `scenario->lights`) | `game_create_objects` → `lights_place` → `scenario_light_place` → `light_new_from_scenario` (Ares `objects/lights.cpp:702, 1995, 1909`; G `0x1800EEE68`, `0x18039E16C`, `0x18039DCF8`) | every element at map load; no object is made |
| **sbsp `markers[]` + `marker light palette[]` + `marker light palette index[]`** | `lights_initialize_for_new_structure_bsp` → `structure_bsp_light_place` (Ares `lights.cpp:448, 2014–2060`; G `0x18039D81C`) | at BSP activation, for each element m of `marker light palette index` (parallel to `markers`) with a valid palette index and a resolving `ligh`: an unattached light at `markers[m].position`, forward / up = rows 0 / 1 of the matrix of `markers[m].rotation`, scale 1; deleted with the BSP |
| object `attachments[]` of type `ligh` | `attachments_new` → `light_new_attached` (G `0x18034AD18`) | any object (Baboon draws these) |
| effect light parts; `nclt` dynamic lights | Ares `effects/effects.cpp:6503`; `cutscene/new_cinematic_lighting_definitions.cpp:126` | effect / script |

Kit `[tag]`: 33 `light volumes` placements in 11 of 49 scenarios (mainmenu 7, spacecamp 6, s3d_waterfall 5,
040_voi 4, 050_floodvoi 3, …); guardian and B-map have none. sbsp `marker light palette` is non-empty in 6
BSPs (020_base × 4, the main menu's `bsp_lobbies`, `test\box`): e.g. marker `base_flicker_light` →
`levels\solo\020_base\lights\base_flicker.light`. Elsewhere markers exist with palette index −1. Halo 3 has no
light-fixture object type or scenario block. `scenario_structure_lighting_info` lights are lightmapper-only
(round 1 E.7).

Placement element, 140 bytes (same offsets in Ares `scenario/scenario_lights.h` and G `0x18039EAE8`,
`0x18039DCF8`):

| Off | Kit field | Runtime use |
|---|---|---|
| 0 | `type` (palette index) | → `ligh`; invalid → no light |
| 2 | `name` | script lookup |
| 4 | object datum (80 bytes) | only `position` (+8) and `rotation` (+20). `placement flags`, `bsp policy`, parent, scale are **not read**: "not automatically" lights are placed too |
| 84 | device datum | not read |
| 92 | `type` sphere / frustum | with custom geometry only |
| 94 | `flags` | bit 0 `custom geometry`: geometry from this element, not the tag; bit 2 `cinematic_only`: lights only while a cinematic runs |
| 96 | `lightmap type`: 0 use light tag setting, 1 dynamic only, 2 dynamic with lightmaps, 3 lightmaps only | **3 → not created, unless the tag has a `Lens Flare`** (then it is created and it lights). 0–2 → created. (Lightmap lights are made only in the tool's game mode.) |
| 98–107 | `lightmap flags`, `lightmap half life`, `lightmap light scale` | no reader (grep over all Ares `.cpp`): bake only |
| 108 | `target point` | aim, below |
| 120–139 | `width`, `height scale`, `field of view` (radians), `falloff distance`, `cutoff distance` | custom geometry: sphere radius = cutoff; frustum near width = max(width, 1e-4), height scale, fov, falloff, cutoff |

Kit: `lightmap type` 0 × 32, 1 × 1; custom geometry × 4; cinematic_only × 0; type frustum 19, sphere 14.

```
M = matrix4x3_rotation_from_angles(yaw, pitch, roll)            [G 0x18011FCE8]
forward = M.up = (-sin p, -cos p sin r, cos p cos r)   (zero rotation points +Z);   up = M.left
t = normalize(target - position); zero length -> forward; frustum and dot(t, forward) < 0.5 -> forward
target_position = position + t * (sphere ? radius : dot(forward, t) * cutoff)
tag "shadow casting" -> position += t * 0.001;  scale 1;  creation_time = -1
```

Without custom geometry: sphere radius = the tag's `maximum distance`; frustum near width / height scale / fov
from the tag, falloff = cutoff = `maximum distance` (Ares `lights.cpp:968–1039`).

### 7.2 `light` tag (148 bytes; offsets as G reads them)

| Off | Field | Use |
|---|---|---|
| 0 | `flags` | 0 `allow shadows and gels` ("expensive": per-light pass); 1 `shadow casting`; 2 first person only; 3 third person only; 4 no splitscreen; 7 move to camera in first person; 8 `never priority cull`; 9 needs `game_can_use_flashlights`. Bits 5, 6 are not tested (G `0x1803A0148`, `0x18039E274`) |
| 4 | `type` | 0 sphere, 1 frustum |
| 8 | `maximum distance` | sphere radius, frustum cutoff, simple-light range |
| 12, 16, 20 | `frustum near width`, `frustum height scale`, `frustum field of view` | frustum (§14: loose tags hold the fov in degrees) |
| 24, 60 | `color`, `intensity` functions | colour = color(in, range) × intensity(in, range); `in` = seconds since creation (÷ `destroy light after` if > 0), range 0.5, or the owning object's named functions |
| 96 | `gel bitmap` | expensive pass only |
| 112, 116, 120 | `distance diffusion` (size), `angular smoothness`, `percent spherical` | falloff, 7.3 |
| 124 | `destroy light after` | unattached lights |
| 128–130 | `near priority`, `far priority`, `transition distance` | 7.3. 277 kit tags hold the older `illumination fade distance` / `shadow fade distance` instead: use index 0 `[inferred]` |
| 132 | `Lens Flare` | 7.4 |

Kit (597 `light` tags): sphere 279, none expensive; frustum 318, 291 expensive + shadow casting (50 with a gel).

### 7.3 How a light draws

**Per light, per frame**

1. `light_update_state` (G `0x18039E274`): off when its object is a parentless weapon; colour as 7.2 (× change
   colour × attachment scale if attached); **active ⇔ colour ≠ 0**. Active lights join clusters by bounding
   sphere.
2. `light_prepare_for_window` (G `0x18039E740`): `size = clamp(lod_radius / (max(dist, 0.1)·2·fov_scale), 0, 1)
   ^ power[transition]`; `priority = (1 − size)·far[far priority] + size·near[near priority]`;
   `distance_fade = clamp((priority − 0.3)·5, 0, 1)`. near {5, 20, 9, 8, 7, 6, 5, 4, 3, 2, 1, −5}, far {0, 10,
   3, 2, 1, 0.5, 0, −0.5, −1, −2, −3, −10}, power {1, 3, 1.7, 1, 0.6, 0.3}. A default tag at fov scale 1 is
   full to 5 radii and gone at 8.33.
3. Camera visibility lists the lights of visible clusters that pass the sphere test and
   `light_theoretically_produces_light` (G `0x1803A0148`): active, a colour channel > 0.08, distance_fade > 0,
   cinematic_only → a cinematic is running, has a cluster, the flag tests. Cap 50 (Ares
   `visibility/visibility_collection.h:122`).

**Two paths** — `fade_and_process_highest_priority_visible_lights` (G `0x1802A4EEC`):

| | Simple ("gpu") | Expensive ("cpu") |
|---|---|---|
| Which | flag bit 0 clear | flag bit 0 set **and** a frustum with fov < π − 1e-4; a sphere here draws nothing (`setup_shadow_camera_and_projection` fails, G `0x1802A3BFC`; none exist in the kit) |
| When | before albedo (`build_simple_light_draw_list`) | after `render_lightmap_shadows` (`c_lights_view::render`) |
| Cap | `max gpu dynamic lights` (default tag 6), 8 slots | `max cpu dynamic lights` (default tag 2) |

Caps: scenario `performance throttles`, else the rasterizer globals' default, element = windows − 1 (Ares
`rasterizer/rasterizer_performance_throttles.cpp:128`). **MCC only:** a video-quality setting scales both by
0.5 / 1 / 3 (G `0x1800D862C`). `never priority cull` lights always run (scale × distance_fade²). The others
sort by priority (16 kept): above the cut they fade in 1/frame, below it out `max(36 − 2·priority, 1)`/frame;
scale = `m_light_intensity_scale·(min(fade, 100)/100·distance_fade)²`. Letterbox cinematic: all 16 at full
scale. `m_light_intensity_scale = illum_render_scale` (= `2^(self_illum_exposure − exposure stops)`, round 1
§7) × `render_light_intensity` (1) × scripted scale (1) (Ares `render/views/render_view.inl:139`); the shader
also multiplies by `g_exposure`. A static preview can take fade = 100 for every light under the caps.

**`s_simple_light`, 5 float4** — `initialize_simple_light` (G `0x1802A4D38`):

| Row | xyz | w |
|---|---|---|
| 0 | position | size |
| 1 | −direction | sphere % (1 for a simple sphere) |
| 2 | colour·scale / max(size, 1e-6) | smoothness (≤ 0 → 1) |
| 3 | x `size·(size + d²)/d²`, y cone_scale, z `−size/d²` | cone_offset |
| 4 | x `d²` | |

`d` = max distance (≤ 0 → 5); angle ≤ 0 → 0.5; `cone_scale = (1 − sphere)^(1/smooth) / (1 − cos(angle/2))`,
`cone_offset = −cone_scale·cos(angle/2)`. Shader (HLSL `simple_lights_fx`): skip if dist² ≥ row4.x;
`f = max(1e-4, (1/(size + dist²), dot(L, row1.xyz))·row3.xy + row3.zw)`; radiance =
colour·sat(f.x)·sat(f.y^smooth + sphere). In the simple list, position = light position, direction = forward,
distance and fov **from the tag** (never custom geometry) (G `0x1802A5438`). Registers: PS count (n, n, n, n)
0x310000, 640 bytes at 0x310001 (G `0x1802A562C`); decorator VS count (n, 0, 5, 0) 0x150028, data 0x150000.
Consumers, each re-submitting the list: static lighting, first person, transparents, patchy fog, texture
camera (PS: material models, terrain, water, `static_per_vertex_color`); decorators (VS). **This is how a
simple light lights structure and objects: inside their ordinary lit pass**, no extra geometry pass.

**Expensive pass** — `render_cpu_light_callback` (G `0x1802A4CC0`) → `submit_visibility_and_render`
(G `0x1802A43FC`):

1. Geometry (G `0x18039EC5C`): `skew = (target − position) / dot(target − position, forward)`; apex
   `origin = position − skew·near_width / (2·tan(fov/2))`; `inverse_aspect = height scale × gel height/width`.
2. `compute_visibility` (G `0x1802A4310`): the light's own collection (one projection), kept to items the
   camera sees.
3. Shadow camera at the apex along forward; `z_far = offset + cutoff`, `z_near = max(offset, z_far/100)`;
   orthographic if fov < 1e-4. Matrices: Ares `render/render_lights.cpp:167–271`.
4. If `shadow casting`: depth-only into `shadow_1`, **512 × 512** (G `0x1808AC40C`), objects then structure,
   entry `shadow_generate`, z mode 4 (write; slope bias 1.414, bias 0.0008).
5. Targets accum LDR 12 + HDR 13, depth 3; **additive**; z mode 5 (test only; slope −0.1, bias −2e-7); cull cw.
6. Constants: the simple-light buffer = this light alone, count 1 (origin, colour × scale, size, d = cutoff,
   direction = skew, angle = fov); VS `Shadow_Projection` 0x2B0000; PS `p_lighting_constant_0` 0x2E0000 = its
   third row; `p_lighting_constant_1` 0x2E0001 = (−forward, `0.5·|near pixel| / (far − near) / (ortho ? 1 :
   near)`); gel transform 0x2E0004 = (1, 1, 0, 0); bool `dynamic_light_shadowing` 0x8250001; six clip planes
   0x6A0000 = the unit box of shadow texture space (`SV_ClipDistance`). **No stencil volume.**
7. Gel extern = gel bitmap image 0, wrap, trilinear; none → the default 2D texture (Ares
   `render_methods/render_method_submit.cpp:525`).
8. Re-draw the lit structure parts, then objects, with entry **9 `dynamic_light`, or 17
   `dynamic_light_cinematic` during a cinematic** (3×3 vs 5×5 PCF). Samplers cleared.

### 7.4 Lens flares on lights; cinematic lighting

* `light_submit_lens_flares` (G `0x1803A046C`) runs for each light in the frame's visible list, so the flare
  needs the light active, non-black and inside its fade range. Unattached: the light's position / forward;
  attached: the first attachment marker. Colour = light colour × intensity, scale = light scale, age = time
  since creation. The rest is round 1 E.6.
* Scenario `cinematic lighting palette[]` → `nclt`; applied only by script (`cinematic_light_object`,
  `cinematic_lights_initialize_for_shot`; Ares `cutscene/cinematic_lighting.cpp:466, 395`): object SH =
  `sampled_lighting_scale` × probe + cone lights, plus unattached lights. Nothing at load. Kit: non-empty in
  030_outskirts 2, 040_voi 4, 110_hc 1, mainmenu 4.

MCC vs Ares in this area: scenario offsets differ (lights +456, flocks +1504); `build_simple_light_draw_list`
and `c_lights_view::render` are inlined; no debug globals; a zero cap processes nothing (Ares still fades
out); the quality multiplier on the caps; a per-frame copy of light position / forward.

---

## 8. Cluster palettes: scenario → sbsp *(main author; carry-over from round 1 §11 rows 5–6, §13 q3)*

### 8.1 Where it happens

In the tools' structure-BSP load function (T `0x140890250`, read as disassembly: it will not decompile;
S `0x1403DE3B0`; strings "tried to load structure bsps 0x%x out of range", "failed to load structure bsp
0x%x"), in this order:

| # | Call | T | S |
|---|---|---|---|
| 1 | cluster data + palettes (this section) | `0x140938200` | `0x14045DF30` |
| 2 | decorators (unless the editor predicate holds) then cubemap lists (§5.3, §4) | `0x140938160` | `0x14045DE90` |
| 3 | zone-resource visit → the slot-5 proc of every game system that has one: `c_decal_system` (§6.1), `object_placement` (§1.7), `ai`, `s_decorator_lightmap_sampler` | `0x140B031A0` → `0x14084BD70` | `0x140610CF0` → `0x14061DF90` → `0x140421AA0` |

The game has no counterpart: it reads the sbsp cluster fields and palettes from the cache file (round 1 §5, §7).

### 8.2 The rule `[read]` T `0x140938200` (S `0x14045DF30`: same strings and call shape, not diffed line by line)

Source: scenario `scenario cluster data[bsp index]` (104 bytes): `bsp` reference +0; per-cluster blocks
`acoustics` +16, `OLD background sounds` +28, `sound environments` +40, `cluster centroids` +56 (12-byte
points), `weather properties` +68, `atmospheric properties` +80, `camera fx properties` +92; `bsp checksum` +52.

```
stale = (cluster data.bsp checksum != sbsp.import info checksum)
     || (cluster data.cluster centroids.count != sbsp.clusters.count)            [T 0x1408157F0]
the six sbsp palettes are cleared; the six per-cluster blocks are resized to centroids.count
for each sbsp cluster c:
    if stale:   if any of the cluster's six bounds == FLT_MAX -> src = NONE
                else centre = midpoint of the cluster bounds;
                     src = index of the nearest centroid (squared distance, first wins; centroids with a
                           component >= 1.8e19 are skipped);  none -> NONE
    else        src = c                                                           <- direct index
    if src valid and src < the counts of OLD background sounds, sound environments, weather, atmospheric:
        cluster.acoustics (+28)         = acoustics[src]                 (short)
        cluster.background sound (+32)  = OLD background sounds[src]
        cluster.sound environment (+34) = sound environments[src]
        cluster.weather (+36)           = weather properties[src]
        cluster.atmosphere index (+25)  = atmospheric properties[src]    (byte)
        cluster.camera fx index (+26)   = camera fx properties[src]      (byte)
    else all six = NONE (-1)
the six per-cluster blocks are resized to sbsp.clusters.count (in memory)
palettes copied whole, scenario -> sbsp:  acoustics palette (+1216 -> +280), OLD background sound palette
   (+1228 -> +292), sound environment palette (+1240 -> +304), weather palette (+1252 -> +136),
   atmosphere (+1264 -> sbsp atmosphere palette +148), camera fx palette (+1276 -> +160)
```

So the matching rule is: **direct cluster index when the stored checksum and the centroid count both match the
sbsp; otherwise each cluster takes the entry whose stored centroid is nearest to the centre of the cluster's
bounds.** The indices are indices into the scenario's palettes, which become the sbsp's palettes unchanged.

Guardian (round 1's "25 cluster-data entries for 26 clusters"): the *inline* scenario block is stale (25
entries, checksum 269486594), but the `scenario_cluster_data_resource` tag has 26 entries and the sbsp's
checksum 302781714 `[tag]` (§13.3); since the resource replaces the inline block at load (§1.8), the tools use
the direct index. A previewer that reads only the inline copy must use the nearest-centroid branch. B-map:
every count and checksum matches (bsp_110: checksum 0).

---

## 9. Effects and ambient things *(sub-agent)*

| Thing | Rule | Evidence |
|---|---|---|
| **Effect scenery** (`efsc`) | a plain object: its type procedures are empty; the placement is the object datum only. It draws through object `attachments[]`: `effe` → `effect_new_looping` (attached at `marker`, looping) while `primary scale` is unset or on; `ligh`; `lens`; `lsnd`. For type 13 only, the first `attachments_update` waits for the object's first update. Loop: after the last event go to `loop start event` (else 0); parallel-event effects restart when all events are dead. Kit (293 tags): 240 with one `effe`, 22 one `lens`, 16 `effe` + `lsnd`, 2 `effe` + `ligh`; none uses `primary scale`, `creation effect` or widgets. 769 placements in 36 scenarios. | Ares `effects/effect_scenery.cpp`, `effects/effects.cpp:5444, 5661`; G table `0x1808B0C10`, `0x18034AD18`, `0x18034AED8`, `0x18014D0B8` |
| Scenery-less effects | no such scenario block; effects start from attachments, weather, `creation effect`, or script | `[tag]` definition; Ares |
| Sound scenery (`ssce`) | exists (0–220 per scenario), audio only, no geometry | §1.6 |
| Weather | `effect_new_weather` has one caller: round 1 E.5's cluster path (the camera cluster's atmosphere setting); nothing else starts at load | Ares `sky_atm/atmosphere.cpp:1097` |
| Wind | the `wind` tag feeds **decorators only**: `render_decorators` takes `structure bsps[camera bsp].wind`, else the globals default, then `s_wind_definition::update` and `setup_wind_constants` (one caller each). Cloth and leaf systems use `cloth_update_wind`: a tag-free random direction (turned ≤ 0.15 rad per frame, 20° off the pole), length `(|x_scale| + 0.0075)·0.08`, time = ticks·0.3, × the tag's `wind scale`. Antennas: none. Particle "wind": the particle's own parameters. Per frame a previewer supplies round 1 E.4's values to decorators, and game time + a kept random state to cloth and leaves. | G `0x18027F8B4`, `0x1806008F8`, `0x1806007F0`, `0x1803C8A7C`; Ares `objects/widgets/cloth.cpp:499`, `effects/particle_movement_definitions.cpp:493` |
| Flocks | need no script: at BSP activation each `flocks[]` element with an active `bsp` and `not initially created` clear gets a flock; while a source's cluster is active it spawns `boid creature` in the source radius up to `boid count` max, one per `production frequency` interval. Kit: 167 in 23 scenarios (guardian 6, B-map 28). | G `0x18056C234`, `0x1805DE038`; Ares `ai/ai_flocks.cpp:1350, 897` |
| Creatures, giants | `creatures[]`: 0 placed kit-wide. `giants[]`: 4 kit-wide, all "not automatically" | `[tag]` |
| sbsp `widget references` (marker index + `lswd` leaf system) | leaf systems attached to BSP markers; kit: 1 (deadlock). Consumer not read. | `[tag]`; *(main author)* |

### 9.1 Scenario root blocks: what a level shows with no script ("load" = created or drawn at level load)

| Block(s) | What | Load | Checked at (Ares unless noted) |
|---|---|---|---|
| `structure bsps` | sbsp, design, lighting info, wind, cubemap bitmap | yes | `scenario/scenario.cpp:492` |
| `structure seams` | seams | no draw | round 1 E.3 |
| `skies` | sky objects | yes | `objects/object_placement.cpp:1581` |
| `zone set pvs`, `zone sets`, `zone set switch trigger volumes` | active BSPs, visibility | selects | `scenario_zone_sets.cpp:44` |
| `zone set audibility`, `acoustics palette`, `OLD background sound palette`, `sound environment palette`, `acoustic spaces`, `sound effect collection` | sound | audio only | `game_audibility_shim.cpp:64` |
| `lighting zone sets`, `detail object collection palette` | — | no reader | grep |
| `weather palette`, `atmosphere`, `camera fx palette`, `scenario cluster data` | per-cluster selections | yes, **through the sbsp copy** (§8) | T `0x140938200`; `atmosphere.cpp:440, 1097`; `render_player_view.cpp:1091` |
| `campaign players`, `override player representations` | player models | no | `players.cpp:2518` |
| `editor scenario data`, `comments`, `unused scenario environment objects`, `editor folders`, `zone debugger` | editor data | editor only | `[inferred]` |
| `scenario resources` | split copies of the placement blocks | **tools: replace the inline blocks** (§1.8); game: no | T `0x1408161F0` |
| `object names`, `object_salts` | names, ids | no | `scenario.cpp:941` |
| `scenery`, `bipeds`, `vehicles`, `equipment`, `weapons`, `machines`, `terminals`, `controls`, `crates`, `creatures`, `giants`, `effect scenery` + palettes | placed objects | yes (§1) | `object_placement.cpp:853, 909` |
| `sound scenery` + palette | sound objects | audio only | same |
| `device groups` | initial device power / position | yes (§12) | `devices/devices.cpp:605, 771` |
| `light volumes` + palette | lights | yes (§7) | §7.1 |
| `mv * palette` × 7, `sandbox budget`, `budget references` | Forge lists | no | `scenario_map_variant.cpp:1057` |
| `soft ceilings`, `soft surfaces`, `trigger volumes`, `scenario kill triggers`, `scenario safe zone triggers` | physics, volumes | no | `scenario_soft_ceilings.cpp:607` |
| `player starting profile`, `player starting locations`, `spawn data`, `* influence(r)(s)` × 17 | spawning | no | `game_engine_spawn_influencer.cpp:1605` |
| `recorded animations`, `cutscene flags`, `cutscene camera points`, `cutscene titles`, `cinematics`, `cortana effects`, `cinematic lighting palette` | cinematics | script | `cinematic_lighting.cpp:484` |
| `decals` + palette | placed decals | yes, **through the sbsp copy** (§6) | T `0x140ADB9C0`; round 1 E.1 |
| `decorators` | decorator placements | yes, **through the sbsp bake** (§5) | T `0x140935DF0` |
| `cubemaps` | cubemap positions | yes, through the cluster lists (§4) | T `0x140AB84B0` |
| `style pallette`, `squad groups`, `zones`, `mission scenes`, `character palette`, `ai pathfinding data`, `ai user hint data`, `ai recording references`, `scripting data`, `Orders`, `Triggers`, `reference frames`, `ai objectives`, `mission dialogue` | AI | no | `[inferred]` `ai/*.cpp` |
| `squads` | AI squads | only with flag `initially placed` (§10) | `ai/squads.cpp:454` |
| `script string data`, `scripts`, `globals`, `references`, `source files`, `hs unit seats`, `hs syntax datums`, `shared references` | HaloScript | script | `hs/hs.cpp:795` |
| `atmospheric` | fog, weather effect | yes | `atmosphere.cpp:440, 1097` |
| `camera effects`, `global screen effect` | exposure, bloom; always-on screen settings | yes | `render_player_view.cpp:1091`; `effects/screen_effect.cpp:352` |
| `screen effect references` | — | unchecked | no Ares field |
| `flock palette`, `flocks` | ambient creatures | yes | above |
| `interpolators` | shader function input (the function stays at 0 until a script starts it) | no | `scenario_interpolators.cpp:134` |
| `chocalate mountain(s)` | minimum object luminance | yes (§2.3) | `chocalate_mountain_definitions.cpp:86` |
| `new lightmaps`, `airprobes` | lighting data | yes | `render_structure.cpp:301` |
| `performance throttles` | light caps, fades | yes | §7.3 |
| `designer zones` | tag-load zones | selects `[inferred]` | `game.cpp:961` |
| `campaign metagame`, `scavenger hunt objects`, `custom object names`, `chapter title text`, `subtitles`, `objectives`, `type`, `flags`, ids, `local north` | game data, text | no | `campaign_metagame.cpp:1747`; `cinematics.cpp:852` |

---

## 10. AI and scripted spawns *(sub-agent; Sapien rows by the main author)*

| Fact | Evidence |
|---|---|
| `ai_place` (campaign or multiplayer, not a predicted client) → `squads_create_for_new_map` creates only squads whose `flags` has **`initially placed`**, plus clumps and flocks; the rest wait for script | `[read]` Ares `ai/ai.cpp:513–521`, `ai/squads.cpp:455–470` |
| `[tag]` B-map: 0 of 188 squads are `initially placed` (0 of 347 in 010_jungle + 040_voi); 210 fire-teams, 570 starting locations | §13.1 |
| So a static preview shows **no squads**, no scripted objects (`not automatically`: B-map 328 crates, 85 bipeds, 109 scenery), no cinematic objects. What it does show from the "AI" side: the placed corpses (all 136 B-map bipeds are `dead`, 135 with a stored pose) and flocks | §1.6, §9 |
| Sapien shows squads on demand: its AI menu builds the commands "Place squads" / "Erase squads" (S `0x1400E2150`), i.e. it runs the same squad placement the script functions run; a `c_squad_starting_point_name_render_game_view_message_handler` class draws starting-point names in the game view. The handlers' bodies were not traced. | `[read]` S strings / RTTI |
| A previewer wanting "Sapien-like" squads would need the squad → fire-team → starting-location → character → unit chain (round 0 notes: templated squads read the `sqtm`), which is outside what the game does at load | `[inferred]` |

---

## 11. Object draw distance, LOD and fade *(sub-agent)*

`model` fields (`s_model_level_of_detail`, model +0x40): `disappear distance`, `begin fade distance`,
`animation lod distance`, `reduce to L1`, `instance disappear distance`, `lod_render_model`.

**Fade** — `visibility_render_objects_compute_lod_transparency` `[read]` Ares
`visibility/visibility_render_objects.cpp:299`, G `0x18020B868` (asm). `d = |camera − bounding centre| ×
camera field_of_view_scale`; dead biped: × (1 + 2.125·clamp(idle seconds/20, 0, 1)). A child uses its
**ultimate parent's model** values. Datum flag "cinematic lod" (bit 19) → all 255.

```
if begin_fade > 0 and disappear - begin_fade > 0.0001:
    m = throttle.object_fade_modifier  (x per-type table when > 1 window: weapon 0.8, equipment 0.5, crate 0.5)
    m = clamp(m, 0.001, 3)             <- MCC; Ares clamps to 1
    disappear *= m; begin_fade *= m; instance_dist = min(instance_dist * m, disappear)
model_alpha:    if disappear > 0 and disappear - begin_fade > 0.0001:
                    0 at d >= disappear, linear from 1 at begin_fade
                else by size: clamp((sphere diameter in pixels - 30) / 6, 0, 1)
instance_alpha: D = instance_dist, or 7 x radius if <= 0;  0 at d >= D, linear from 1 at 0.7 D
```

`model_alpha == 0` → the object is not collected at all `[read]` Ares
`visibility/visibility_collection_objects.cpp:407`. `[tag]` masterchief 40 / 37.5; warthog 130 / 120;
crate_packing 0 / 0 (the size rule). MCC's detail setting multiplies the fade and lod modifiers by 0.5 / 1 / 3
`[read]` G `0x1800D862C`. There are no per-type draw-distance rules beyond the per-type modifier table above
and the shadow-casting defaults of §3.

**Drawing the alpha**: a stencil stipple, not blending `[read]` Ares `rasterizer/rasterizer_stipple.cpp:140`,
`rasterizer_states.cpp:961`; G `0x1802B4B0C`. The stencil's low bits hold a screen dither pattern
(`stencil_stipple`: 4×4, 2×2, 1×1 blocks; even bit = block y, odd bit = x xor y). Object draws use ref =
`model_alpha >> 3` | flag bits 5–7, read mask 31, pass when `ref ≥ stencil`: 32 levels, 255 = every pixel.

**LOD** `[read]` Ares `visibility_render_objects.cpp:755`, G `0x18020C108` ✓ — two levels, only if the model
has a `lod_render_model`, not in a cinematic, `reduce to L1` ≠ 0:

```
d = |camera - root bounding centre|   (x 1.7 for a dead biped; not scaled by field of view)
d /= throttle.object_lod_modifier     (when > 0.0001; not in a cinematic or terminal)
cutoff = reduce_to_L1 x zoom magnification of the player's weapon
d += 0.5 if the last LOD was low, d -= 0.5 if it was high;   low if d > cutoff else high
```

Low = the `lod_render_model` drawn with **one node** and one region; high = `render model` `[read]` Ares
`render_objects_static_lighting.cpp:543`, G `0x18028B0C8`. There is no per-region or per-permutation LOD at
run time: each region draws its current permutation's mesh `[read]` Ares `:693`. `[tag]` assault rifle has
`lod_assault_rifle`; masterchief, warthog: none.

---

## 12. Device machines and controls at rest *(sub-agent)*

| Step | Rule | Evidence |
|---|---|---|
| Groups | scenario `device groups[]` (40 bytes: `name`, `initial value`, `flags`) → one runtime group each, value = `initial value` | `[read]` G `0x180393280` |
| Power | `power group` set → that group's value; NONE → a private group = **0 if `initially off (0.0)` else 1** | `[read]` G `0x180394554` |
| Position | `position group` set → its value; NONE → a private group = **1 if `initially open (1.0)` else 0** (`can change only once` copied) | same |
| Flags | `position reversed`, `not usable from any side`, `closes without power` → device flags 1, 2, 4 | same |
| Animations | position channel = the graph animation **named `position`** (string id 134), power channel = the animation named **`power`** (135); fallback: an overlay of that name in the current mode | `[read]` G `0x1803956C0`, `0x180395788`; Ares `devices/devices.cpp:1572–1608` |
| Evaluation | first update: the position channel at playback ratio `position` (`1 − position` if reversed), the power channel at ratio `power`; both applied to the node orientations, position first; node matrices recomputed | `[read]` Ares `devices/devices.cpp:286–437, 543–568`; G `0x180393490` |
| Automatic doors | a door machine without `does not operate automatically` opens (group → 1) only while a non-giant unit is inside `automatic activation radius` (0 → bounding radius) and closes after `door open time`. Nobody near → it stays as placed. Gear machines advance position every tick | `[read]` Ares `devices/device_machines.cpp:361–470`; G `0x1803A5B54` |

At rest: a door shows frame 0 of `position` unless it is `initially open` or its group's `initial value` > 0; a
lift sits at its group value; an unpowered device shows frame 0 of `power`. `[tag]` B-map: 82 machines
(`position group` set 35, `initially open` 12, `initially off` 15, 64 with `does not operate automatically`);
34 device groups, `initial value` 0 × 31, 1.0 × 3.

---

## 13. Kit data check *(sub-agent)*

All figures `[tag]`. **G** = `levels\multi\guardian\guardian.scenario`; **B** =
`levels\solo\020_base\020_base.scenario` (10 BSPs `020_bsp_000..110`). Read with `blam-tag-shell inspect --all
--full --json`. Round 1 Appendix A holds the world-side counts for guardian and 010_jungle.

### 13.1 Counts (placements / palette)

| block | G | B | | block | G | B |
|---|---|---|---|---|---|---|
| `scenery` | 76 / 25 | 604 / 71 | | `object names` / `editor folders` | 41 / 20 | 411 / 75 |
| `bipeds` | 0 / 0 | 136 / 4 | | `device groups` / `skies` | 0 / 1 | 34 / 2 |
| `vehicles` | 0 / 4 | 17 / 6 | | `squads` / `squad groups` / `zones` | 0 | 188 / 45 / 12 |
| `equipment` | 12 / 13 | 65 / 12 | | `cubemaps` / `airprobes` | 26 / 0 | 192 / 104 |
| `weapons` | 20 / 18 | 72 / 20 | | `cinematic lighting palette` / `cinematics` | 0 / 0 | 0 / 8 |
| `machines` | 0 / 0 | 82 / 15 | | `designer zones` / `zone sets` | 0 / 1 | 20 / 23 |
| `controls` | 0 / 0 | 24 / 3 | | `scenario cluster data` | 1 | 10 |
| `sound scenery` | 0 / 0 | 220 / 16 | | `player starting locations` / `… profile` | 1 / 1 | 4 / 18 |
| `effect scenery` | 3 / 2 | 8 / 27 | | `trigger volumes` / `scenario kill triggers` | 7 / 0 | 237 / 7 |
| `light volumes` | 0 / 0 | 0 / 3 | | `mv` vehicle / weapon / equipment / scenery / teleporters / goals / spawners `palette` | 1/28/18/17/3/9/19 | 0 |
| `crates` | 83 / 51 | 833 / 64 | | `decorators[0]`: `sets` / `decorator count` | 4 / 6548 | 31 / 19872 |
| `creatures` | 0 / 3 | 0 / 6 | | `decals` / `decal palette` | 237 / 8 | 1094 / 128 |
| `flocks` / `flock palette` | 6 / 2 | 28 / 4 | | `terminals`, `giants` | 0 | 0 |

Squads (B): `initially placed` on 0 of 188. `new split resources[0]`: 19 references, all files exist (both).
Unresolved palette references (none used): G `crate palette` 1; B `machine palette` 1, `decal palette` 1,
`light volumes palette[0]`.

### 13.2 Placement fields

`placement flags` bits **in the tag layout**: 0 `not automatically`, 1–3 `unused0..2`, 4 `lock type to env.
object`, 5 `lock transform to env. object`, 6 `never placed`, 7 `lock name to env. object`, 8 `create at rest`,
9 `store orientations`, 10 `pvs bound`, 11 `startup`. Bits 1–3 and 11 are never set.

| B block (n) | bit : count | no flag | `origin bsp index` −1 | `source` structure | `name` set | `scale` | `variant name` |
|---|---|---|---|---|---|---|---|
| scenery 604 | 0:109 4:99 5:124 6:1 7:15 8:7 10:398 | 52 | 36 | 27 | 199 | 0 × 485, 1 × 54, 0.2–0.8 × 65 | 78 |
| bipeds 136 | 0:85 8:135 9:135 10:62 | 0 | 136 | 0 | 1 | 0 | 0 |
| vehicles 17 | 0:1 8:6 9:2 | 10 | 17 | 0 | 11 | 0 | 6 (`wrecked`) |
| equipment 65 | 0:8 8:39 9:4 | 22 | 65 | 0 | 8 | 0 | — |
| weapons 72 | 0:19 8:54 | 18 | 72 | 0 | 19 | 0 | 0 |
| machines 82 | 0:1 4:45 5:48 7:14 8:4 | 31 | 2 | 43 | 50 | 0 × 38, 1 × 44 | — |
| controls 24 | 0:2 | 22 | 0 | 0 | 22 | 0 | — |
| sound scenery 220 | 0:14 | 206 | 0 | 0 | 14 | 0 | — |
| effect scenery 8 | 0:4 10:2 | 2 | 0 | 0 | 4 | 0 | — |
| crates 833 | 0:328 7:1 8:681 9:519 10:16 | 61 | 833 | 0 | 82 | 0 | 7 |

* G: only bit 8, on equipment 12, weapons 20, crates 8 of 83. `origin bsp index` 0 on scenery, effect scenery
  and 2 crates, else −1; `source` editor. `scale` 0 except 4.0 on the halogram. No variant, parent or manual BSP.
* `bsp policy` is `default` except `manual bsp placement` on B machines 8, crates 17; `manual bsp flags` ≠ 0:
  B scenery 5, machines 11, crates 17. `transform flags`, `active change colors`: 0 everywhere.
* `parent id` set on 4 (B): scenery[368] `ark_closed_base` → parent object "main_sky" (= `skies[0]/name`),
  parent marker "ark"; machines[3, 4, 81] `elevator_hangar_door` → "elevator_evac_02", markers "front" / "back".
* `light airprobe name` set: B scenery 7, machines 55. `node orientations` non-empty (B): bipeds 135, crates
  518, equipment 4, vehicles 2.
* B controls: `position group` set 22; `initially off` 10. Weapon `rounds left` ≠ 0: G 1, B 60.

Guardian `multiplayer data`:

| field | scenery 76 | equipment 12 | weapons 20 | crates 83 |
|---|---|---|---|---|
| `game engine symmetric placement` | ignore | ignore | ignore | ignore 70, symmetric 8, asymmetric 5 |
| `game engine flags` | 0 | 0x3FF × 2 (powerups) | 0 | **0** |
| `owner team` | neutral 53, defender 12, attacker 11 | neutral | neutral | neutral 56, defender 23, attacker 4 |
| `spawn time` | 0 | 0 × 8, 180 × 2, 60, 90 | 15 × 8, 30 × 6, 180 × 3, 120 × 2, 90 | 0 × 77, 180 × 6 |

B: `game engine flags` 0x3FF + `owner team` attacker on scenery 90, crates 486, weapons 61, equipment 32 (the
multiplayer data is ignored in campaign).

### 13.3 Inline vs resource tags

Root block counts are equal everywhere. Object resources carry their own `names`, `editor folders` and
`structure references`; placement name / folder / parent / BSP fields index those.

| resource | G | B |
|---|---|---|
| scenery (`scenerys`, `crates`) | **values differ**: scenery 37 (position 21, max 0.22 wu; rotation 32), crates 14 (position 12, max 0.36 wu; `spawn order` 5) | equal after the index remap |
| weapons | 3 differ: `spawn time` 45 in the resource, 15 inline; 1 position by 1.44 wu | equal |
| decals | same multiset, other order | same multiset, other order |
| cluster data | **resource is current**: 26 per-cluster elements, `bsp checksum` 302781714 = sbsp; inline 25, 269486594 | identical |
| decorators | `sets[2]` 3525 placements vs 3479 inline | identical |
| the other 12 | empty or equal | equal |

`can attach to bsp flags` (B): for crates, bipeds, vehicles, weapons, equipment the inline copy holds only the
bsp 000 / 060 bits where the resource names the real BSP (differs on crates 321 of 833, bipeds 80, equipment
36, weapons 29, vehicles 10). Both observations agree with §1.8: the resource is the copy the tools use.

### 13.4 Lightmap probes

| | G | B |
|---|---|---|
| `scenario_lightmap` `airprobes` / `scenery probes` / `device machine probes` | 0 / 76 / 0 | 104 / 637 / 86 (1 probe each) |
| placements with a probe | scenery 76 of 76, same order | scenery 588 of 604, machines 82 of 82 |
| probes matching no placement | 0 | 49 scenery, 4 machine |

* Key = the whole `object id` struct, equal on every matched pair. Examples: `scenery probes[0]` (G):
  `object id` {−1077411832, 0, 6 scenery, 1 editor}, `dominant light direction` (0.316, 0.820, 0.478) (shorts
  read as halves), red terms 0.579, −0.165, 0.097, …; `airprobes[0]` (B): position (43.674, 8.328, −9.712),
  name "100_aira", `manual bsp flags` 256; `device machine probes[0]` (B): bounds x −67.899..−63.999,
  y 106.64..109.24, z 0.118..2.098, `probes[0]/position` (−65.949, 107.94, 0.168).
* Per Lbsp (B, bsp 000 … 110): `airprobes` 15, 14, 14, 4, 5, 29, 15, 4, 4, 0; `probes` 367, 161, 625, 224, 111,
  577, 852, 80, 233, 0; `bsp per-vertex data` 307, 287, 496, 98, 202, 455, 433, 178, 135, 0; `clusters` and
  `instances` = the sbsp's. Each airprobe sits in exactly one Lbsp, a BSP whose bit is set in its `manual bsp
  flags` (17 have two bits; the lowest is used in 99 of 104).

### 13.5 Structure BSP side; cubemaps

| | G | 000 | 010 | 030 | 040 | 050 | 060 | 070 | 080 | 100 | 110 |
|---|---|---|---|---|---|---|---|---|---|---|---|
| `environment objects` / palette | 0 / 0 | 21 / 5 | 11 / 3 | 8 / 3 | 4 / 2 | 2 / 1 | 12 / 3 | 12 / 1 | 4 / 2 | 0 | 0 |
| `markers` / `marker light palette` | 0 / 0 | 0 / 0 | 4 / 2 | 0 / 0 | 1 / 1 | 4 / 2 | 0 / 0 | 0 / 0 | 2 / 1 | 0 | 0 |

* Empty in all 11 (as round 1 A.9.1): root `decorator sets`, `runtime decals`, the six palettes of §8; cluster
  `decorator groups`, `cluster cubemaps` (232 clusters).
* Environment object palette: `model` (`.render_model`) resolves 20 of 20; `definition` is always spelled
  `.scenery`, so 9 of 20 do not resolve (the tag is a `.device_machine`).
* Cubemaps: G 26 = 26 images; B `cubemaps` 192 (128 px × 32, 64 × 84, 32 × 76) = images in
  `020_base_020_bsp_<b>_cubemaps` 000..080: 25, 19, 29, 16, 8, 21, 64, 10. bsp_100's reference names a file not
  in the kit; bsp_110's is NONE.

### 13.6 Kit-wide (49 `.scenario`, 143 sbsp)

* `light volumes`: 33 in 11 scenarios, all with an all-zero `object id`; `effect scenery` 769 (36 scenarios);
  `flocks` 167 (23); `creatures` 0; `giants` 4 (040_voi 1, 070_waste 1, 100_citadel 2); `terminals` 7
  (070_waste 3, 100_citadel 3, 120_halo 1).
* Scenery `Lightmapping policy` ≠ `Tag Default`: **0 of 9,378**; `Pathfinding policy` non-default: 451.
* sbsp: `markers` 141 in 37 BSPs; `marker light palette` 14 entries in 6; `environment objects` 2,021 in 45;
  `object fake lightprobes` 0 in 143; `widget references` 1; `decorator sets`, `runtime decals` 0 in all 143.
* Guardian `object names[]/object_type`, `scenario_datum_index` are −1 on all 41 though all are used (the tools
  fill them at scenario postprocess, T `0x140D27970`); B has them filled.

### 13.7 Round 1 §11 ("what loose tags lack"), rows changed or added by this round

| The game reads | Loose-tag state | Rebuild | Section |
|---|---|---|---|
| Placement blocks | inline copy may be stale | take each type from its `scenario_*_resource` tag when one exists | §1.8 |
| `placement flags` | 12-option layout in the file vs 9 in the definitions | read by option name | §1.0 |
| `can attach to bsp flags`; sky `active on bsps` | partial / zero | position + policy rule; sky from cluster sky indices | §1.7 |
| cluster `atmosphere index`, `camera fx index`, `weather`, sound indices; the six sbsp palettes | −1 / empty | direct index or nearest centroid; palettes copied | §8 (replaces rows 5–6 "inferred") |
| instance `cubemap 0 bitmap index` | **final as stored** | none | §4 (replaces row 10) |
| sbsp `runtime decals` + cluster ranges | empty | scenario decals, origin + 0.1·up, bucketed by cluster | §6.1 (replaces row 11) |
| `decal_system` per-decal runtime fields | zero | option mapping | §6.2 (replaces row 12 "inferred") |
| decorator runtime blocks and baked light | empty | §5.2–5.3 | §5 (replaces row 13) |
| cluster `pvs bound object` lists | empty | not needed: create pvs-bound placements directly, as the editor does | §1.11 |
| `object names[]` type / datum index | −1 in some scenarios | fill from the placements' `name` | §13.6 |
| `light` tag `frustum field of view` | degrees on disk; 4 tags with height scale 0 | radians; 0 → 1 `[inferred]` | §14 |

---

## 14. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | **Does Sapien show `not automatically` placements, and through what?** | S `0x14095DCA0`, `0x14095E310` read: both skip them. Other callers of the scenario-object creator in S are the folder creator, AI and pathfinding. The Sapien GUI's own object code (`g_editor_object_indices` asserts) was not located. |
| 2 | **What sets Sapien's editor predicate** (byte `0x142987FC8`), and so whether an ordinary Sapien session bakes decorators or draws them through the `decorator_edit` path. | All 19 xrefs to the byte listed: 18 compares and one store of 0 (scenario open, `0x14009F7F3`). The predicate's three uses match Ares `game_in_editor()`. |
| 3 | **Postprocess mode per host**: which tool commands and which editors run tag postprocess with mode 0 (the branch that merges resources and derives decal runtime fields). | Mode = bit 0 of the tag-load flags (T `0x1407BD3F3`); the callers' flag values were not traced. Kit tags have every derived field zero on disk. |
| 4 | **Who converts the 12-option `placement flags` in kit files to the 9 bits both MCC binaries test.** | G and S test 0x80 / 0x100 for pvs bound / startup; the files store 0x400 / 0x800. A by-name layout upgrade in the tag loader is implied, not read. |
| 5 | Decal depth-bias constants in MCC (Ares: slope −0.5, bias −0.000005). | Aligned float search in G for −0.000005: no hit. `set_z_buffer_mode` (G `0x180277F90`) was not read for mode 6. |
| 6 | S's cluster-data and cubemap builders were matched to T's by strings and call order, not diffed line by line. The `ai` slot-5 proc (T `0x140589410`) was not read. | — |
| 7 | Designer zones: the tag-side rule that removes a palette entry's objects when a zone set does not require its designer zone. | Runtime test only (tag availability in the active zone set). |
| 8 | Goal objects: do the goal crates draw geometry, and how are boundaries drawn (`multiplayer_object_submit_boundary`)? | Not hidden by flag; filtered by game type; models not opened. |
| 9 | The placement rotation formula was read from G `0x18011FCE8` but not checked against a pitched placement. | — |
| 10 | sbsp `environment objects` negative is an offset scan in G, not a proof (§1.9). `control_place`, `object_place`, `machine_new` are not defined as code in G. | Ares grep agrees. |
| 11 | Shadow apply: the blend equation (`_alpha_blend_inv_alpha_blend`) and the sign of `p_lighting_constant_9`; the exact cross-section of the shadow box (`light_build_intermediate_geometry`, G `0x18039EC5C`). | Ares call sites and HLSL only; "dst × darken" is inferred. |
| 12 | MCC airprobe blend: the 6 nearest over all BSPs, or per BSP? | In G `0x18022B8D4` the farthest-distance register is reset per BSP, the count is not. |
| 13 | SH helper bodies in G (`0x18026A5B0`, `0x18026A790`, `0x18026AD1C`), first-person lighting and cinematic SH lights rest on Ares only; the object-hit and bounce branches of `c_geometry_sampler::sample` were checked by constants and branch order only (no decompile). | — |
| 14 | Which placements get a `scenery probes` entry is the lightmapper's rule. | Kit counts only (§13.4). |
| 15 | Decorators: which host bakes shipping maps (the bake needs a D3D device); the reader of `don't render on low settings`; the bounce lobe's R / G terms (the decompiler shows B only; symmetry assumed); no baked output exists in the kit to check against. | T `0x140C5A1D0` early-out read; G draw and T bake searched. |
| 16 | `light` tags: `frustum field of view` is a real in degrees on disk and 4 frustum tags have height scale 0, while the runtime takes radians and divides by the height scale — a build-time conversion is implied, not read. 277 older-layout tags are assumed to load with default priorities. Which MCC video option drives the ×0.5 / 1 / 3 cap multiplier. | Nothing in G; T was not searched for it. |
| 17 | `screen effect references` (scenario root): no field in Ares' scenario struct. sbsp `widget references`: consumer not read. | grep only. |
| 18 | Retail Xbox 360 behaviour was not checked (the 360 database was not opened this round). | — |

---

## Appendix F. Function index

Addresses are given inline where they are used; this lists where each database's names live. All names were
saved into the databases.

| Database | Names added this round | Sections |
|---|---|---|
| `halo3.dll.i64` (G) | `object_placement_*` family, `object_new*`, `object_type_*`, `device_*`, per-type `*_place`, `c_map_variant__*` (41) | §1, §12 |
| | object lighting, `c_geometry_sampler::*`, `c_lighting_interface::*`, `c_object_renderer::*`, `c_lightmap_shadows_view::*`, `visibility_render_objects_*`, `performance_throttles_apply_video_settings_mcc` (53) | §2, §3, §11 |
| | decorator draw callees: `set_stencil_mode`, `set_z_buffer_mode`, `draw_instanced_vertices`, `s_wind_definition::update`, … (23) | §5.4 |
| | `lights.cpp` functions, `c_lights_view::*`, light callbacks, `attachments_new/_update`, `effect_new_looping`, `game_create_objects`, `flock_place/_new` (42) | §7, §9 |
| `tool.exe.i64` (T) | decorator bake / light / sort / edit draw and helpers (25) | §5 |
| | `scenario_structure_bsp_load_mcc` `0x140890250`, `structure_bsp_build_cluster_data_from_scenario_mcc` `0x140938200`, `scenario_cluster_data_is_stale_mcc` `0x1408157F0`, `structure_bsp_build_decorators_and_cubemaps_from_scenario_mcc` `0x140938160`, `structure_bsp_build_runtime_decals_from_scenario_mcc` `0x140ADB9C0`, `c_decal_definition__postprocess_block_proc` `0x140A87A20`, `structure_import_build_instanced_geometry_instance_mcc` `0x140185B20`, `structure_import_assign_instance_nearest_cubemap_mcc` `0x14017D060`, `game_systems_attach_to_structure_bsp_register_resources_mcc` `0x14084BD70`, `object_placement_attach_bsp_register_resources_mcc` `0x140D24590`, `object_placement_compute_can_attach_to_bsp_flags_mcc` `0x140D27C30`, `scenario_object_compute_bsp_mask_from_position_mcc` `0x140D23F40`, `scenario_postprocess_mcc` `0x140927010`, `scenario_resources_load_mcc` `0x140815B60`, `scenario_resources_merge_into_scenario_mcc` `0x1408161F0` (20) | §1.7, §1.8, §4, §6, §8 |
| `halo3_sapien.exe.i64` (S) | the S counterparts named in §1.2, §1.11, §5.6, §6, §8.1 (19) | — |

