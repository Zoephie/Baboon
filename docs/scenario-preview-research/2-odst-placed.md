# Halo 3: ODST (MCC) — placed objects, object lighting, decorators, decals, lights, effects: the delta from Halo 3

Research round 2, ODST. Builds on `1-odst-level.md` (frame order, structure, lightmaps, sky). Scope:
everything that *stands in* a level and how it is lit and drawn there.

## 0. Sources, method, evidence tags, and one incident

| Tag | Meaning |
|---|---|
| `[read]` | Read from the ODST game build `~/Halo/halo3odst_mcc/atlas_tag_test.exe.i64` (image base `0x140000000`); the address is given. Halo 3 side = Ares, cited `file:line` under `/Users/camden/Source/MonkeyNuts/Ares/source/`. |
| `[tag]` | Seen in a kit tag with `blam-tag-shell` (`~/Halo/halo3odst_mcc/tags`, `~/Halo/halo3_mcc/tags`). |
| `[def]` | Seen in `definitions/halo3odst_mcc/<group>.json` against `definitions/halo3_mcc/<group>.json`. |
| `[hlsl]` | Seen in a kit `hlsl_include` tag. |
| `[inferred]` | A conclusion not read directly. |

Bounds on every statement below:

- **"Same as Halo 3" means**: the ODST function was decompiled and compared with the named Ares
  function. No Halo 3 database was opened.
- **Build flavour.** `atlas_tag_test` is a *tag build with editor code*; Ares is the Halo 3 *cache
  build*. Three of the differences found (§3.1 probe location, §5 cluster cubemap build, §6 decorator
  runtime build) are load-time steps a cache build has already done. They are marked
  **tag-vs-cache**, not ODST-vs-Halo 3: they describe what a loose-tag previewer must do, and the
  Halo 3 tag side has to be confirmed by the Halo 3 researcher.
- **Functions were located by assert anchors** (61,303 `{expression, file, line}` records indexed from
  the binary; index in scratch `r2-odst/asserts.tsv`).
- **The tool database was never opened.** Nothing here is `[read, tool]`.
- **Incident.** The ODST IDA instance crashed during a batch decompile at 14:31 (crash report
  `~/Library/Logs/DiagnosticReports/ida-2026-12-09-143115.ips`). No function had been renamed and
  nothing was saved: `atlas_tag_test.exe.i64` is unchanged (13:55). The crash left IDA's unpacked
  working files beside it — `atlas_tag_test.exe.id0/.id1/.id2/.nam/.til` in `~/Halo/halo3odst_mcc/`.
  I did not delete them (kit folders are read-only for this task) and did not reopen the database,
  because the reopen would raise a restore dialog that cannot be answered from here. Deleting those
  five files discards the crashed session and restores the saved state. The items the crash cut short
  are in §13.

## 1. The differences that matter (short list)

| # | Difference | Kind |
|---|---|---|
| 1 | Scenario **resource tags are authoritative**: at scenario load the game clears the inline blocks of every resource type with a non-null reference and refills them from the `scenario_*_resource` tag (plus per-BSP layer resources). Resource-local name / folder / BSP indices are remapped. | load path (§2.1) |
| 2 | 15 object types: `arg_device` inserted at 4. Every object-type mask is renumbered. Devices (machine, control, terminal, arg device) now take **variant name and change colours** from the placement (`has_permutation` mask `0x2BB7`; Halo 3 `0x1447`). | ODST engine |
| 3 | In the hub almost nothing is placed automatically: in `h100` 1,611 of 1,618 scenery and 1,188 of 1,203 crates carry `not automatically`. ODST adds `object_create_folder` / `object_destroy_folder` (editor folders are runtime data) and per-placement "deleted" flags. | ODST engine + data |
| 4 | Placement flag bit 9 `render as default in vision mode` → object byte `+202`; such objects are skipped by the VISR class pass (stay class 4). | ODST only |
| 5 | Object light probes (air, scenery, machine) are read **per BSP from the `Lbsp`**, indices packed `bsp << 24 \| index`; scenario-level airprobes are a fallback (BSP byte 254). Halo 3 (cache) reads them from the `scenario_lightmap` root. | tag-vs-cache |
| 6 | "Search sideways" lighting rays are scaled by the object's bounding radius in ODST; Halo 3 uses the fixed table. | ODST engine |
| 7 | Faded objects use the same **`stipple` entry-point pre-pass** as instances (entry 18, then stencil mode 22). | ODST engine |
| 8 | Object fade distance modifier is clamped to **[0.001, 3]** (Halo 3: [ε, 1]). | ODST engine |
| 9 | Throttle flag `high quality shadows` widens the shadow-caster set (crates, anything that passes the shadow rule) and switches off the caster-count distance throttle. Halo 3 MCC never reads the flag. | ODST MCC |
| 10 | Decorators: fade distances × `max(width/1280, height/720)`; decorator pixels are marked in stencil by a full-screen `stencil_depth_fail` pass after the draw instead of a stencil mode during it. Kit sbsp tags hold **no** decorator runtime data: it is built at BSP load from the scenario. | ODST engine; tag-vs-cache |
| 11 | Kit sbsp tags hold no `cluster cubemaps` and no `runtime decals`; cluster cubemaps are built at BSP load from the scenario `cubemaps` (rule in §5). | tag-vs-cache |
| 12 | Object attachment gains `flags`; a flagged effect attachment is replaced by the scenario's `tchou shader effect HACK` effect. | ODST only |
| 13 | `render_mesh_part` binds the lightmap-UV stream only for `static_per_pixel` / `lightmap_debug_mode`; Halo 3 binds it for any entry point. | ODST engine |

Checked and the same as Halo 3: placement walk and skip rules, zone-set object switching, PVS-bound
objects, per-type `place` procs (except the arg device and two device details), probe refresh cadence and
interpolation, entry-point choice for objects, PRT remap, shadow geometry/resolution/modes, cubemap
search and blend, LOD choice, scenario lights and BSP marker lights, squads and flocks at load,
`add_cluster_to_pvs` for decals.

## 2. Placement → object creation

### 2.1 Which copy of the placements is real (coordinator question a)

`[read]` Game scenario load `0x1402F9680`: `tag_load('scnr', name, 0x44)` (`0x40` = defer postprocess,
`0x04` = do not load children) → apply load parameters → load children (`0x1403561C0`) →
`tag_postprocess` (`0x140357DC0`), which calls the group postprocess with `mode = load flags & 1 = 0`.
The scenario postprocess `0x1404E5520(scenario, mode)` runs, **only when `mode == 0`**:
`scenario_load_resources` (`0x1404EEB50` → `0x1404EEB70`), HS source merge (`0x1404EE900`), AI
resource merge (`0x1404EE750`), duplicate-id repair (`0x1404E9CD0`).

`scenario_load_resources` `0x1404EEB70` `[read]`, for `scenario resources[0]` → `new split resources[0]`:

1. For each of 19 resource types whose reference is not NONE: every owned scenario block is
   **cleared**. A non-empty block first logs *"'%s' referenced by resource '%s' that is about to be
   stomped over isn't empty!"*.
2. `0x1404EFFC0` loads the resource tag, copies its blocks into the scenario (`0x1404F0140`), unloads
   it and sets the reference to NONE in memory. A NONE reference logs *"missing scenario resource"* and
   leaves that type's inline blocks alone.
3. Per-BSP layer resources (`scenery`, `biped`, `device`, `decal`, `decorator per-bsp resources`) are
   appended after the primary one.
4. Index remap (`0x1404F07A0`): placement elements are appended; `object names` and `editor folders`
   are matched to the scenario's or appended; `structure bsps` are matched; palettes of a per-BSP
   layer are matched to the existing palette.

So **the resource tags win**; the inline blocks are a stale mirror whenever a reference is set. A
resource holds its own `names`, `structure references` and `editor folders` blocks: name index,
editor folder, origin BSP, manual/attach BSP flags in a resource placement are **local** until
remapped. The tool was not checked `[inferred: same source file]`. Loaders that pass flag bit 0
(e.g. `0x140352E80`, flags `0x85`) skip the merge; who uses them was not traced.

| # | Resource | Group | Scenario blocks it owns |
|---|---|---|---|
| 0 | scenery | `*cen` | scenery, scenery palette, **crates, crate palette** (+ per-BSP) |
| 1 | bipeds | `*ipd` | bipeds, biped palette (+ per-BSP) |
| 2–5 | vehicles / equipment / weapons / sound_scenery | `*ehi` `*qip` `*eap` `*sce` | the block and its palette |
| 6 | lights | `*igh` | light volumes, light volumes palette |
| 7 | devices | `dgr*` | device groups, machines, terminals, **arg devices**, controls and their palettes (+ per-BSP) |
| 8 | effect_scenery | `*fsc` | effect scenery, palette |
| 9 | decals | `dec*` | decal palette, decals (+ per-BSP) |
| 10–13 | cinematics / trigger_volumes / cluster data / comment flags | `cin*` `trg*` `clu*` `/**/` | cinematics, cutscene flags, camera points, recorded animations / trigger volumes / scenario cluster data, acoustics, weather, atmosphere, camera fx palettes / comments |
| 14 | creatures | `*rea` | creatures, palette |
| 15 | structure lighting | `sslt` | no scenario block |
| 16 | decorators | `dc*s` | `decorators` through a custom handler (+ per-BSP) |
| 17–18 | sky_references / cubemap info | `sky*` `cub*` | skies / cubemaps |

Not in any resource: giants, flocks, squads (AI has its own resource), airprobes.

`[tag]` `h100`: all 19 references set, 11 `decorator per-bsp resources`
(`resources\h100_000\h100.scenario_decorators_resource` …). Counts agree with the inline copy for
scenery (1,618), crates (1,203), machines (594), decals (4,913). Decorator set 0: primary 88 +
per-BSP 8,109 + 30,299 + 17,610 + 10,536 + 9,998 + 12,148 + 5,118 + 1,675 + 238 + 0 + 0 = **95,819**,
equal to inline `sets[0]`, which confirms the append rule. The `decorator count` field (41,337 in
every copy) is a stale counter, not the placement total.

### 2.2 The walk

`[read]` Same shape as Ares `objects/object_placement.cpp`; ODST addresses:

| Function | ODST | Ares | Result |
|---|---|---|---|
| `object_placement_create_global_objects` | `0x140AF9C90` | `:853` | Same: for each type with a placement and palette block, place when `!not automatically && startup && (editor \|\| !pvs bound)`. 15 types. |
| `object_placement_create_active_zone_set_objects` | `0x140AF9620` | `:909` | Same: skies whose `active on bsps` meets the mask; then every not-yet-existing, non-global, non-PVS-bound placement with `can attach to bsp flags & mask` and `!not automatically`; persistent objects only on BSPs never processed. |
| `object_placement_data_new_from_scenario_object` | `0x140AF9FC0` | `:508` | Same plus bit 9 (below). |
| `object_new_from_scenario_internal` | `0x140AC12B0` | `objects.cpp:10839` | Same: skip when the palette index is NONE or the name is already taken. |
| `object_placement_prepare_for_new_zone_set` | `0x140AFB210` | `:364` | Same (limbo for persistent objects, delete otherwise, players kept). |
| `object_can_exist_in_new_bsp_zone_set` | `0x140AF8E70` | `:1513` | **ODST adds**: a sky object exists iff its sky reference's `active on bsps` meets the new mask. |
| `get_runtime_object_placement_policy` | `0x140AF8D90` | `:1198` | Same; "always placed" types = biped, vehicle, weapon, equipment, crate, creature, giant (`0x380F`). |
| `object_definition_has_persistent_state` | `0x140AF8F70` | `:1148` | Same + arg device (`0x3B3F`); scenery only if the model has `new damage info`. |
| `objects_activation` (PVS-bound) | `0x140AC9FA0` | `objects.cpp:1064` | Same loop shape: a cluster entering the PVS creates the placements in its `pvs bound object references`. ODST also consults the deleted flag (§2.4) here `[inferred: it is the flag test's only caller; the use was not read]`. |
| `scenario_objects_synchronize_parent_placement` | `0x140AFCE60` | `:1737` | Called the same way; body not compared. |

Order: object type 0 → 14 (biped, vehicle, weapon, equipment, **arg_device**, terminal, projectile,
scenery, machine, control, sound_scenery, crate, creature, giant, effect_scenery), placements in block
order. Type table `0x1419A3D60`; maximum scenario object datums 6,368 (Halo 3 6,336) `[read]`.

Placement fields applied `[read 0x140AF9FC0]` (offsets in the placement element):

| Field | Rule |
|---|---|
| `placement flags` bit 3 `never placed` | not created |
| position `+8`, rotation `+20` (euler → forward/up), scale `+32` | scale ≤ 0 → 1.0 |
| `bsp policy` `+64` | → runtime policy |
| variant `+84`, change-colour mask `+88`, four colours `+92` | **ODST types 0,1,2,4,5,7,8,9,11,13** (biped, vehicle, weapon, arg device, terminal, scenery, machine, control, crate, giant), element ≥ 108 bytes. Halo 3 per Ares `object_constants.h:91`: biped, vehicle, weapon, scenery, crate, giant only. |
| bit 5 `create at rest` | placement-data flag `0x8` (forced for physical types when placed at level load) |
| bit 9 `render as default in vision mode` | **ODST**: placement-data flag `0x100` → object byte `+202` (`object_new` `0x140ABFAA0`) |
| parent object name `+70`, parent marker `+72`, connection marker `+76` | if the named parent exists (and is not the object itself): attach, and the position becomes the parent's world position |
| multiplayer data | vehicle/weapon `+116`, equipment `+88`, scenery `+128`, crate `+124`; only in multiplayer or editor |

### 2.3 Per-type `place` procs

`[read]` Table from the type definitions (`+104`):

| Type | ODST | Result |
|---|---|---|
| object | `0x140AC1C50` | Same (AI flag). |
| device | `0x140B3AC10` | Same core: power group NONE → private group (off if `initially off`), position group NONE → private group (1.0 if `initially open`, `can change only once`); power and position start at the group's value; `position reversed`, `not usable from any side` copied. (The two initial values are Ares's; the ODST float arguments are lost in the decompile.) **ODST adds**: scenario flag `0x20` `closes without power` → device flag 4; child controls created by attachment (not from the scenario) inherit the parent's groups. |
| arg device | `0x140B8E650` | **ODST only**: copies device flag `can change only once` and the two script indices (`+180`, `+182`). No extra visual state. |
| machine | `0x140B72020` | Flags and pathfinding policy only. |
| control | `0x140B90210` | Flags only. |
| terminal, effect scenery | — | Empty procs. |
| scenery / crate / giant | `0x140B21720` / `0x140B71800` / `0x140B7A740` | Pathfinding policy only. The placement's `Lightmapping policy` is **not read at runtime** (0 = tag default on all 1,618 `h100` scenery `[tag]`). |
| biped / vehicle | `0x140B08E10` / `0x140B1F4C0` | `unit_place` (vitality, flags); vehicle flag 2 plays the closed/open animation. |
| weapon / equipment | `0x140B181C0` / `0x140B0D8C0` | Rounds, at-rest, `does accelerate`. |
| sound scenery | `0x1406F42F0` | Copies seven dwords of the placement. |

Bodies were compared with Ares only for `device_place` (`devices/devices.cpp:932`).

### 2.4 ODST additions

| Feature | What was read |
|---|---|
| Deleted flags | `object_placement_globals` is 800 bytes: BSP mask + 6,368 bits `[read]`. Set by `0x140AFB140`, cleared by `0x140AFB070` / `0x140AFAED0` (the latter takes an object name index), tested by `0x140AFC720`, whose only caller is `objects_activation`. Each asserts the placement has a name **or an editor folder**. The callers of set/clear sit in the 0x1406BE000–0x1406C1200 range `[inferred: object scripting — destroy sets, create clears]`. Empty stubs in Halo 3 (Ares `:436`, `:445`). |
| Folder scripts | `object_create_folder`, `object_create_folder_anew`, `object_destroy_folder` exist `[read: script names]`; handlers not read. `[inferred]` they create every placement in an editor folder regardless of `not automatically`. |
| Structure objects (coordinator question b) | The sbsp `environment objects` are **not** turned into objects directly. On every BSP activation `0x1402F7BF0` → `0x1405069C0` → `0x1404E65F0` *synchronizes* them into the scenario's placement blocks: a placement with source `structure` and the same unique id is updated (`0x1404EB4E0`, per the `lock … to env. object` flags), added when missing (`0x1404E7650`), deleted when the environment object is gone and a lock flag is set (`0x1404EB7A0`). The normal walk then creates them. Halo 3 side not read (not in Ares). `[tag]` `h100`: 8 environment objects in two BSPs (3 + 5); 8 of 1,203 crates have source `structure`. |
| Arg devices / terminals | Ordinary devices (above). PDA objects are not placements (`1-odst-level.md` §5.2). |

### 2.5 What a static preview would show `[tag]`

Automatic (bit 0 clear) placements in `h100` / `sc110`:

| Block | `h100` total | automatic | `sc110` total | automatic |
|---|---|---|---|---|
| scenery | 1,618 | 7 | 308 | 219 |
| crates | 1,203 | 15 | 230 | 139 |
| machines | 594 | 170 | 27 | 11 |
| effect scenery | 161 | 0 | 22 | 22 |
| arg devices / terminals / controls | 31 / 6 / 30 | 29 / 0 / 10 | 0 | — |
| bipeds / vehicles | 76 / 39 | 4 / 18 | 8 / 27 | 8 / 15 |
| weapons / equipment | 52 / 111 | 0 / 0 | 16 / 40 | 15 / 40 |
| sound scenery | 13 | 13 | 38 | 38 |

The hub is script-driven; a preview that honours `not automatically` shows an almost empty `h100`.

## 3. Object lighting

### 3.1 Where the probe comes from

`lights_prepare_for_object_static_new` `0x140B8F5D0` against Ares `objects/object_lights.cpp:178`
`[read]`. Order is the same; the data location differs.

| Step | Rule | ODST vs Halo 3 |
|---|---|---|
| 1 | Model flag `model use sky lighting` → sky probe (step 6) | same |
| 2 | Model flag `model use airprobe lighting` → blended air probes | same |
| 3 | Object `air_probe_index` (`+332`) set → one named air probe, or blended when the name is `all` | ODST value = `bsp << 24 \| index`, "all" = 65,530 (Halo 3: plain index, 30,000) |
| 4 | Object `stock_probe_index` (`+336`) set: scenery → `scenery probes[i]`; machine → `device machine probes[i].probes[0]` | ODST: in the **`Lbsp`** of BSP `index >> 24` (blocks at `Lbsp+448`, `+460`). Halo 3 (cache): `scenario_lightmap` root |
| 5 | Ray sample of the structure lightmap (`lights_distant_lighting_at_point_new` `0x140B8EBA0`), retried sideways, then blended air probes | ray sets the same; **sideways rays × `max(radius, 0.05)` in ODST** |
| 6 | Sky: the cluster's visible sky → its render model's `default lightprobe r/g/b` (9 terms each), dominant light derived from the SH; else the global default sky probe with diffuse (1,1,1), contrast 10 | same (`0x140B8FC70` vs `:688`) |

Index assignment `0x140ACE210`, called at the end of `object_new` `[read]` (Halo 3 does this inline,
`objects.cpp:2342`):

- Lightmap BSP data = the `Lbsp` at block position *object BSP index* in `per-pixel lightmap BSPs`
  when that BSP's per-pixel lightmap is valid, else in `per-vertex lightmap BSPs` (`0x1405984E0`).
  Note this indexes by **position**; the structure renderer matches on the `Lbsp`'s own
  `bsp reference index` (`1-odst-level.md` §4.3).
- Placement `light airprobe name` set: search the object's BSP `Lbsp.airprobes` by name; then every
  BSP's; then the scenario `airprobes` block (BSP byte 254, resolved at sample time to an `Lbsp`
  airprobe of the same name in the active zone set, `0x1406DD230`).
- No air probe: scenery → first `scenery probes` entry with the same object id; machine → same in
  `device machine probes`. Id match = unique id, type, source, and origin BSP when source is
  `structure`.

`[tag]` The `h100` `scenario_lightmap` root has 0 airprobes / scenery probes / device probes and 0
inline `lightmap BSP's`; `h100_000.Lbsp` has 18 / 87 / 43, `h100_030` 24 / 129 / 88. A scan of the 11
game functions that fetch `sLdT` found the root probe blocks read only by a cache-builder function
(`0x140607980`) `[read: offsets only]` — so the cache build moves them to the root, which is what
Ares reads. **tag-vs-cache.**

Probe layouts `[read 0x140B8E860, 0x1406DD230]` (halves → floats): scenery probe (80 bytes) = object
id (8) + 72-byte probe; probe = dominant direction (3 halves + pad), dominant intensity (3 + pad),
red[9], green[9], blue[9]; airprobe (92) = position, name, manual BSP flags, then the same probe at
`+20`. Blended air probes (`0x1406DBE00`): airprobes of every BSP in the zone set, within 60 wu, the
6 nearest, weight `1/max(d, 0.01)³` normalised — same as Ares `geometry_sampling.cpp:1312`.

### 3.2 Ray sample

`c_geometry_sampler::sample` `0x1406DB170` against Ares `geometry/geometry_sampling.cpp:1526` `[read:
control flow and constants]`: same. Object hit → the hit object's cached probe (or its volume
samples); structure hit → per-vertex probe, else lightmap texels, else single probe; bounce light
added along the inverse normal × 1.5 (`0x1417A6114`). ODST tests `lightmap type == none` where
Halo 3 tests "has valid lightmap geometry". The triangle and texel decode functions
(`0x1406D8AE0`, `0x1406D9600`, `0x1406DCCE0`) were not compared beyond their assert lists (identical
in order).

Ray sets (same in both; `r` = `max(bounding radius, 0.4)`, radius floor 0.05):

| Object | Rays (direction × length, start offset) |
|---|---|
| flying | down 2r; up 2r |
| dead biped | down 10r (+up × radius); −object up 3r; −object up 4r (+object up × radius) |
| scenery, biped | −object up 3r; −object up 4r (+object up × radius); down 10r (+up × radius) |
| other | down 10r, start + up × radius (× 0.1 for a vehicle with radius > 2 when scenario flag `big vehicle use center point for light sampling`) |
| sideways | 9 fixed vectors (±10,0,∓5 …, 0,0,−40); used when the object flag is set or the definition has `search cardinal direction lightmaps on failure` |

### 3.3 Refresh, interpolation, constants

`object_refresh_lighting` `0x14092FCF0` against Ares `render/render_objects_static_lighting.cpp:1313`
`[read, constants extracted]`: **same**. Sky objects take their own default probe. Otherwise:
resample when the object moved more than `max(0.05, max(0.2/frames, 0.05) × radius)` and more than
2 frames passed; never while it is visible, still and not cinematic; cadence by projected size
(> 400 px: 2 frames, 200: 5, 100: 8, 50: 15, 10: 45, else 60); interpolation speed
`max(0.08, clamp((speed − 0.15)/29.85 / radius) × 0.2)`, cubemap blend at half that, shadow direction
at a tenth. Shadow direction = −dominant direction (down if shorter than 0.01), `k` forced to
`≤ −0.1`. Shader constants: `setup_object_lighting_for_entry_point` `0x1409552F0` = Ares
`lighting_interface.cpp:245`.

Not read: what first-person and held objects use (children read the ultimate parent's cached state in
the sampler; the "force use own lightprobe" flag's reader was not found).

### 3.4 Entry points for objects

`[read]` `c_object_renderer::render_static_lighting` `0x140978D10` = Ares `render_objects.cpp:1041`:
contexts drawn with `static_prt_quadratic` (8), widgets with `static_sh` (5). `render_mesh_part`
`0x14094D290` = Ares `render_mesh.cpp:493`:

| Mesh | Entry point |
|---|---|
| has vertex colours (mesh flag 0) | `vertex_color_lighting` (14) |
| PRT type none / ambient / linear / quadratic | 5 / 6 / 7 / 8 |
| throttle `disable object PRT`, outside cinematics and terminals | 5 |
| model instances (`0x1409777C0`) | 5 |

There is **no per-pixel or per-vertex lightmapped object path** in either game. ODST difference:
stream binding — vertex-colour buffer if present, else the lightmap-UV buffer only for entry 3 or 13.

### 3.5 Closing round 1's open items 1 and 2

| Item | Answer |
|---|---|
| `render_method_submit_data` `0x1409480A0` | Stores BSP index, cluster reference, instance index, two cubemap references, blend factor, change colours, context in globals, then re-submits the externs of volatility class 2. **No array slice is bound per draw.** |
| Lightprobe texture extern (case 11 of `0x140949D00`) | Binds **bitmap 0** of `Lbsp.lightprobe texture reference` (asserts the group has ≤ 1 bitmap), clamp, filter 9. Depth 8 → DXT pairs: three constants from `compression vectors` components `[0,2,4]`, `[6,8,10]`, `[12,14,16]` (`.i`); depth 4 → uncompressed; bool `using_dxt`. Same as Ares `render_method_submit.cpp:555`. `lightprobe texture array index` in the cluster/instance entry is only a "has per-pixel data" marker and the CPU sampler's bitmap index. |
| Intensity extern (case 12) | Bitmap 0 of `dominant light intensity texture reference`, wrap, filter 9. |
| Per-vertex lightmap stream | Built at load by `0x140597C90` from `bsp per-vertex data[i].lightprobe data[]`: vertex type 6, **stride 20 = 5 × RGBA8**: dominant intensity, then SH term 0–3 as (red[i], green[i], blue[i]). Each is signed RGBE (`0x14062C210`): exponent in quarter steps, mantissa ±127, then every byte + 127 with R in the low byte (`0x14062B0B0`). Shader: `x = 2u − 1; rgb × exp2(a × 31.75)` in `TEXCOORD3–7` `[hlsl]`. Same stream for clusters and instances. |

## 4. Shadows

`[read]` `c_lightmap_shadows_view::render` `0x140969190` against Ares
`render/render_lightmap_shadows.cpp:1313`.

| Item | Rule | ODST vs Halo 3 |
|---|---|---|
| Who casts (`0x140931040` = `:645`) | not `shadowless`, definition not `does not cast shadow`; mode `default` → biped, vehicle, weapon; `never` → none; `always` / `blur` → anything but equipment, projectile, sound scenery | same |
| Loop | root objects flagged shadow-casting, visible, no parent, shadow alpha > 0, at most `max shadow casting objects` before distance throttling (kit: 5) | same without the flag below |
| **`high quality shadows` (throttle bit 3)** | also takes root objects *not* flagged, if they pass the rule above **or are crates**; reads the second alpha byte instead of the first when a render-info byte (`+578`, not identified) is clear; disables the caster-count throttle | **ODST MCC only**; kit default flags = 0 `[tag]` |
| Direction | the object's interpolated shadow direction (§3.3) | same |
| Resolution | `pixels × shadow quality lod / 512`, clamped 16–512, resolve size rounded up to 8; mode point / 2×2 (> 0.18) / bilinear 3×3 (≥ 1) / 4×4 in cinematics | same (constants extracted from `0x14096AB10`) |
| Bounds, receivers | orthographic frustum along the direction; receivers = everything in the shadow collection (structure and objects, self-shadow on) (`0x140968860`, `0x140968510`) | same |
| `blur` mode | `render_ambient` `0x140969570` | same constants |
| Shadow alpha | fades over `radius × 7` past the model's `reduce to L1` distance, × `(clamp(contrast, 2, 8) − 2)/6`; ODST keeps a second, un-faded copy (byte 3) | extra byte is ODST |

Structure does not cast onto objects beyond what the probe carries; no such pass exists in the view
order (`1-odst-level.md` §4.1). Bodies of the generate/apply passes were compared by constants only.

## 5. Cubemaps for objects

`[read]` Search `0x140993E20` / `0x140993E90` = Ares `cubemaps/cubemap_sample.cpp:63, 157`: when the
blend has finished, take the cluster at the object centre, pick the nearest entry of its
`cluster cubemaps`, switch only if it is closer than the current by `(1 − 0.1)²`, keep the previous
as "last" and blend 0 → 1 at half the lighting interpolation speed. Submission `0x140948240` =
`render_method_submit.cpp` (`render_method_submit_dynamic_cubemap`): bitmap `cubemap bitmap index` of
the BSP reference's `cubemap bitmap group reference`, default cube texture otherwise, clamp. Same.

**Building `cluster cubemaps` (tag-vs-cache)** — `0x140728680`, run on every BSP activation
(`0x140506920`) `[read]`:

1. Clear every cluster's `cluster cubemaps`.
2. For each scenario `cubemaps` element in order: find the cluster of this BSP that contains its
   position; if found, append `{position, scenario cubemap index, cubemap bitmap index}` where the
   bitmap index is a **running counter of cubemaps that landed in this BSP**.
3. A cluster left empty takes the entry nearest to the centre of its bounds.

`[tag]` `h100_000` clusters 0 and 1 have 0 `cluster cubemaps`: the kit leaves this to load.

## 6. Decorators

`c_structure_renderer::render_decorators` `0x14093F690` against Ares `render/render_structure.cpp:672`
`[read]` (round 1 open item 7):

| Item | Halo 3 | ODST |
|---|---|---|
| Source at draw time | cluster `decorator groups` + sbsp `decorator sets` + `decorator instance buffer` | same blocks |
| Fade | `scale = throttle / fov scale`; start/end × scale; cull beyond `(1 − early cull) × (end + radius)`; LOD constant `0.7 / (start − end)` | **× `max(width/1280, height/720)`** when `decorator_res_scaled` (`byte_14196545A`; default not read) |
| Stencil | `_stencil_mode_decorators` during the draw | none during the draw; afterwards a full-screen quad, explicit shader 106 `stencil_depth_fail` (`z = 0`), stencil mode 20 (ALWAYS, depth-fail REPLACE, ref and write mask `0x20`), colour targets unbound → decorator pixels get the decal-occlusion bit |
| Sun, wind, shader constants, instanced draws by type | — | same |
| Editor path | absent | draws straight from scenario placements (tag build only) |

**Runtime build (tag-vs-cache)** `0x140504580`, on BSP activation when not in the editor `[read]`:
for each scenario decorator set, placements with `runtime bsp index` = this BSP are grouped by
`cluster index` / `cluster decorator set index` into 60-byte runtime blocks; one instance vertex
buffer (type 20) per set. Runtime block: `+0` count, `+2` set index, `+3` buffer index, `+4` byte
offset, `+8` bounds origin (3) + radius, `+24` bounds scale = `max(extent, 0.0001)/65535` (3),
`+36` sphere centre, `+48` per-type start indices. Instance vertex, 16 bytes (`0x140502CA0`):

| Bytes | Content |
|---|---|
| 0–5 | `u16 (pos − origin) / scale`, clamped 0–65,535 |
| 6 | motion scale |
| 7 | the set type's render-model instance index |
| 8–11 | quaternion `i j k w × sqrt(clamp(scale, −2, 2)) × 127/√2`, signed bytes |
| 12–14 | tint colour × 255 through a colour conversion (`0x14062E4B0`, not read) |
| 15 | ground tint |

Baked light = the placement's `tint color`; the sun term comes from the cluster's visible sky.
`decorator_set` and `decorators.hlsl` have no semantic difference (round 1). `[tag]` every `h100`
sbsp has 0 `decorator sets` and 0 cluster `decorator groups`: nothing is pre-built in the kit.
Whether the placement's `runtime bsp index` / `cluster index` fields are filled in kit tags or
computed at load was not checked.

## 7. Decals

`[read]` `c_decal_system::add_cluster_to_pvs` `0x140646FB0` = Ares `effects/decals.cpp:2363`: when a
cluster enters the PVS, each of its `runtime decals` (`first index` at cluster `+42`, count `+44`;
sbsp block `+360`, 36 bytes = palette index + rotation quaternion + position + scale) is placed with
the scenario `decal palette` system; removed when the cluster leaves. Projection and drawing were
compared in round 1 (§4.9), including `draws only in vision mode`.

`[tag]` Every `h100` sbsp has **0 `runtime decals`**; the scenario has 4,913 `decals` (palette 171).
The step that turns scenario decals into sbsp runtime decals in a tag build was **not found** before
the crash (it is not in `0x1405069C0`). The editor-side functions `0x14064B8A0` / `0x14064FC00` place
a scenario decal directly from the 36-byte scenario element (same layout), which is the rule a
previewer needs: `place(palette[decal palette index], {rotation, position, scale})`.

## 8. Lights

| Source | Rule | ODST vs Halo 3 |
|---|---|---|
| Scenario `light volumes` (`scenario_light_block`) | `light_new_from_scenario` `0x140B696B0` = Ares `objects/lights.cpp:1909`: skipped when `lightmap type` = `lightmaps only` (3) unless the light has a lens flare; position, euler rotation, target point; `cinematic_only` flag | same `[read]`. `[tag]` `h100` and `sc110`: 0 placements. |
| sbsp `markers` + `marker light palette index` | at BSP activation (`0x140B6B7D0` = `:2051`) a light per entry whose palette index is valid | same `[read]`. `[tag]` `h100_000`: 667 index entries but an empty `marker light palette` → no lights. |
| Object attachments of type light | common object code | not compared |
| Dynamic rendering | CPU ("expensive", flag `allow shadows and gels`) lights: one pass per light over structure and objects, limit `max cpu dynamic lights` (kit 2); GPU simple lights: up to 8, 5 constants each, to every shader (`0x140967C40`), limit `max gpu dynamic lights` (kit 6) | `render_lights.cpp`: six assert anchors identical in order; `c_lights_view::render` `0x1409660E0` = `:501`. Bodies not compared. |
| `only affects objects (shadow/gel light only)` (bit 10) | **No reader found**: the 23 functions that fetch a `ligh` tag test only bits 0, 1, 2, 4, 8; `render_lights.cpp` (37 functions) and `lights.cpp` (86) contain no test of `0x400` | open (§13) |

Lights marked `lightmaps only` are baked only; everything else stays dynamic.

## 9. Effects and ambient things

| Thing | Result |
|---|---|
| Effect scenery | An object with empty `new`/`place` procs; what draws is its definition's attachments. **ODST**: attachment element is 36 bytes with `flags` first. `0x140AB2670` `[read]`: an effect attachment flagged `Tchou shader per scenario HACK` is replaced by scenario `tchou shader effect HACK` when set; `saved film Tchou…` by the second reference. Both NONE in `h100`. |
| Sound scenery | Exists as an object; nothing drawn. |
| Flocks | Created per BSP activation for instances on that BSP without `not initially created` (`0x140D6B910` → `0x140D83FE0` = Ares `ai/ai_flocks.cpp:182`). Same. `sc110` has 1. |
| Wind | `get_wind_definition` `0x140EA4050` = Ares `scenario/wind.cpp:103`: the camera cluster's BSP reference `wind` tag, else globals `default wind settings`. Same. Used for decorators; cloth/antenna wind (`cloth_update_wind` `0x140B4FC80`) not read. |
| Weather, scenario-level looping effects, cortana effects | Not read. Cluster `weather` index and the scenario `weather palette` exist in both `[def]`. |

## 10. AI and scripted spawns

`[read]` `ai_place` `0x140D6BC10` = Ares `ai/ai.cpp:513`: in campaign or multiplayer, squads with flag
`initially placed` are created (`0x140E490E0` = `squads.cpp:454`); the clump and flock creators are
empty in both. Everything else is script. Squad data is restructured in ODST (cells, spawn
points/formations, templates) `[def]`; the spawn code was not read.

## 11. Draw distance, LOD, fade

| Item | Rule | ODST vs Halo 3 |
|---|---|---|
| LOD (`0x1408D6CF0` = Ares `visibility/visibility_render_objects.cpp:567, 755`) | low LOD when `lod_render_model` is set, not cinematic, and `distance / object lod threshold modifier > zoom × reduce to L1` (± 0.5 hysteresis); dead objects × 1.7 | same |
| Model fade (`0x1408D72F0` = `:299`) | with `begin fade` and `disappear` distances set: linear between them, both × modifier; otherwise by projected size, 30 → 36 pixels | same maths; **modifier clamp [0.001, 3]** (Halo 3 [ε, 1]) |
| Instance fade | `instance disappear distance` (or `radius × 7`), fading over its last 30 % | same |
| Cinematic LOD flag (object flag bit 19) | full alpha | same |
| Dead-biped distance stretch (`0x140930960` = `render_objects_static_lighting.cpp:709`) | — | ODST applies it only when throttle `high quality shadows` is clear |
| Drawing the fade (`render_object_context` `0x140977500`) | Halo 3: `rasterizer_stipple_set_fade_byte` against the pre-filled stencil | **ODST**: alpha ≠ 255 and the fade pass enabled → all the context's parts drawn with entry **18 `stipple`**, then the normal draw; fade byte also carries heat and first-person bits. So round 1's instance-fade entry point applies to objects. |
| Imposters | None found: no imposter fields in `model` / `render_model` `[def]`; not searched in code. |

## 12. Definition diff (placed and drawn groups)

All `[def]`. Groups with **no semantic difference**: `decorator_set`, `cloth`, `antenna`, `flock`,
`wind`, `render_model`; scenario blocks `scenario_cubemap_block`, `scenario_decal_palette_block`,
`scenario_light_block` (+ struct), every placement block's own data struct
(`scenario_scenery_datum_struct_v4`, unit, weapon, equipment, device, machine, control, terminal,
crate, giant, creature, effect scenery, sound scenery), `scenario_object_permutation_struct`,
`scenario_multiplayer_object_struct`, palettes, `scenario_object_names_block`, `flock_instance_block`,
`scenario_decorator_block`.

| Group | Change | Implication |
|---|---|---|
| `scenario` | `scenario_object_datum_struct`: byte `+65` is `editing bound to bsp` (was pad). `object_location_placement_flags` + bit 9. `object_type_enum_definition` + `arg_device` at 4. | Same 80-byte datum. |
| | New: `arg devices` (184 bytes: object, permutation, device data + two scripts) and palette (max 32 / 256). | §2.3 |
| | `squads` 64 → 108 (cells, spawn points/formations, template; max 335 → 512), `squad patrols`, tasks, zones, areas reworked. | AI only |
| | `scenario_designer_zone_block` + `arg_device` list; `scenario_players_block` 24 → 28; trigger volumes + sectors; `scenario_decals_block` + one `custom`. No layer or child-scenario field in either. | |
| `object` | 248 → 264: + `simulation_interpolation` reference. `object_attachment_block` 32 → 36: + `flags` (`Tchou shader per scenario HACK`, `saved film …`). | Every object group grows by 16. |
| `scenery` | flag `use complex activation`. | |
| `device_arg_device` | ODST only: `device` + `action string`. | |
| `unit`, `biped`, `weapon` | Gameplay fields only (grenade angles, camera heights, movement gates, `target obstructed max distance`). | Not drawing |
| `model` | 392 → 416: + `region sort` block, `grenade targets`; variant 48 → 72 (voice, dialogue effect, `ai character`). | `region sort` reader not found |
| `decal_system` | flag 9 `draws only in vision mode`; embedded render-method changes (round 1). | |
| `light` | flag 10 `only affects objects (shadow/gel light only)`. | §8 |
| `lens_flare` | Halo 3 MCC's reworked reflection (156 bytes) vs ODST's 48. | Per-kit layout |
| `effect` | emitter + `custom shape` (`pecp`), GPU data moved to a block; flags differ (Halo 3: `heavy performance`, `half resolution`; ODST: `turn off near fade on enhanced graphics`, `custom points` shape). | Per-kit layout |
| `light_volume_system` | 380 → 360 (GPU data as a block). | |
| `scenario_lightmap*` | Structs identical (round 1). | §3.1 |

## 13. Kit data check and what the kit leaves to load

`[tag]` beyond the tables above:

| Check | `h100` | `sc110` |
|---|---|---|
| Object placements by block | scenery 1,618; crates 1,203; machines 594; effect scenery 161; equipment 111; bipeds 76; weapons 52; vehicles 39; arg devices 31; controls 30; sound scenery 13; terminals 6; giants/creatures 0 | scenery 308; crates 230; equipment 40; sound scenery 38; vehicles 27; machines 27; effect scenery 22; weapons 16; bipeds 8 |
| Palettes | scenery 103, crate 70, machine 62, effect scenery 43, weapon 17, vehicle 10, control 9, equipment 8, arg device 7, biped 7, terminal 7 | scenery 32, crate 35, weapon 17, vehicle 12, equipment 11, machine 6 |
| Other | object names 300; device groups 83; decals 4,913 / palette 171; cubemaps 61; scenario airprobes 151; squads 369; flocks 0; light volumes 0; editor folders 274; `campaign type` hub | names 52; decals 863 / 85; cubemaps 78; airprobes 66; squads 283; flocks 1; editor folders 72 |
| Placement values | all `scale` 0 or 1 except 23; variant set on 188 scenery, 95 crates, 6 arg devices, 4 bipeds, 4 vehicles, 1 machine; `bsp policy` manual on 18 scenery, 37 machines, 29 arg devices, 14 vehicles, 4 crates; `Lightmapping policy` 0 everywhere | — |
| Bit 9 (vision default) | set on 883 crates (`0x721`, `0x321`, `0x1721`, `0x7A1`) | 25 crates, 8 bipeds |

Left for load (not in kit tags): merged placements (§2.1), `cluster cubemaps` (§5), decorator
runtime blocks and instance buffers (§6), `runtime decals` (§7), per-vertex lightmap vertex buffers
(§3.5), structure-object synchronisation (§2.4), object probe indices (§3.1).

**Inline lightmap form.** `scenario_lightmap_find_bsp` `0x140598E10` and `0x140597050` read only the
two reference blocks; none of the 11 game functions that fetch `sLdT` reads the inline
`lightmap BSP's` block (`+64`) `[read]`. A `scenario_lightmap` that holds its BSP data inline
therefore gives ODST **no lightmap** for those BSPs (type "none": default lighting, sky probes for
objects) unless a load-time upgrade exists, which was not found and not excluded.

## 14. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | Where a tag build fills sbsp `runtime decals` from scenario `decals`. | Not in `0x1405069C0` / `0x140506920`; the search that followed crashed IDA. |
| 2 | Placement flag bits 10 and 12: set on most `h100` scenery and machines (`0x421`, `0x1421`) and on 21 of 22 `sc110` effect scenery, unnamed in both definitions; the Halo 3 kit (`010_jungle`) also has bit 9 on at least 205 placements and bit 10 on at least 410 (ten commonest flag values counted) although its definition stops at bit 8. | No test of `0x400` / `0x1000` in the 0x140AF8000–0x140AFE000 functions. Whether Halo 3 data's bit 9 means the same as ODST's is unknown. |
| 3 | Reader of light flag `only affects objects`. | §8. Tool not checked. |
| 4 | Does the tool merge scenario resources the same way, and do load flags with bit 0 (which skip the merge) occur in normal use? | Game path read; tool database not opened. |
| 5 | Halo 3 tag builds: probes per `Lbsp` or at the root; cluster-cubemap and decorator build rules. | Ares is a cache build; needs the Halo 3 kit and tool. |
| 6 | Handlers of `object_create_folder` / `object_destroy_folder`; VISR class given to scavenger-hunt scenery and crates (`0x140B3E550` returns the scenario `scavenger hunt objects` index; the assigned class is lost in the decompile). | Names and the lookup read only. |
| 7 | `decorator_res_scaled` default; the decorator tint colour conversion `0x14062E4B0`; whether placement `runtime bsp index` / `cluster index` are stored or computed. | Not read. |
| 8 | Dynamic-light, shadow generate/apply, decal projection bodies; first-person object lighting; weather; cloth/antenna wind; `model` `region sort`. | Compared by call order, anchors or constants only, or not read. |
| 9 | A load-time upgrade of inline `lightmap BSP's`. | §13. |
| 10 | Tool-side postprocess (what lightmapping writes into scenery/device probes, per-vertex data). | Tool database not opened. |

## 15. Functions identified this round

**Not saved in the database** (no renames were made; the session crashed). Names follow Ares, `__`
for `::`; those marked † have no Ares counterpart.

| Address | Name |
|---|---|
| `0x140AF9FC0` / `0x140AF9C90` / `0x140AF9620` | `object_placement_data_new_from_scenario_object` / `object_placement_create_global_objects` / `object_placement_create_active_zone_set_objects` |
| `0x140AFB210` / `0x140AF8E70` / `0x140AF8D90` / `0x140AF8F70` | `object_placement_prepare_for_new_zone_set` / `object_can_exist_in_new_bsp_zone_set` / `get_runtime_object_placement_policy` / `object_definition_has_persistent_state` |
| `0x140AFA7B0` / `0x140AFCBB0` / `0x140AFCAD0` / `0x140AFCE60` | `object_placement_initialize` / `scenario_object_is_placed_globally` / `scenario_object_has_persistent_state` / `scenario_objects_synchronize_parent_placement` |
| `0x140AFB140` / `0x140AFB070` / `0x140AFAED0` / `0x140AFC720` | `object_placement_mark_object_on_delete` / †`…_clear_deleted` / `object_placement_mark_name_on_create` / †`scenario_object_not_deleted` |
| `0x140AC11A0` / `0x140AC12B0` / `0x140ABFAA0` / `0x140AFED90` / `0x140AFE040` | `object_new_from_scenario` / `…_internal` / `object_new` / `object_type_place` / `object_type_definition_get` |
| `0x140AC9FA0` / `0x140ACE210` | `objects_activation` / †`object_find_lightmap_probe_indices` |
| `0x140B3AC10` / `0x140B8E650` / `0x140B72020` / `0x140B21720` | `device_place` / †`arg_device_place` / `machine_place` / `scenery_place` |
| `0x140B8F5D0` / `0x140B8EBA0` / `0x140B8EAD0` / `0x140B8FC70` / `0x140B8E860` | `lights_prepare_for_object_static_new` / `lights_distant_lighting_at_point_new` / `lights_airprobe_lighting_at_point_new` / `lights_sky_lighing_at_point_new` / `convert_probe_to_lighting_sample` |
| `0x1406DB170` / `0x1406DBE00` / `0x1406DD230` / `0x1405984E0` | `c_geometry_sampler__sample` / `__sample_air_probes` / `__sample_one_air_probe` / †`scenario_lightmap_get_bsp_data_for_objects` |
| `0x14092FCF0` / `0x14092F830` / `0x140930960` / `0x140931040` / `0x1409552F0` | `object_refresh_lighting` / `object_get_cached_render_state` / `render_object_calculate_lod_transparency` / `render_object_has_lightmap_shadow` / `c_lighting_interface__setup_object_lighting_for_entry_point` |
| `0x140978D10` / `0x140977290` / `0x140977CB0` / `0x140977500` / `0x140977B20` / `0x1409777C0` | `c_object_renderer__render_static_lighting` / `__render_albedo` / `__render_object_contexts` / `__render_object_context` / `__render_object_context_mesh_part` / `__render_object_context_instances` |
| `0x14094D290` / `0x140949D00` / `0x140948240` / `0x140948980` | `render_mesh_part_default` / †`render_method_submit_extern_texture` / `render_method_submit_dynamic_cubemap` / `render_method_submit_single_extern` |
| `0x140597C90` / `0x14062C210` | †`scenario_lightmap_build_pervertex_vertex_buffer` / †`real_rgb_to_signed_rgbe` |
| `0x1408D72F0` / `0x1408D6CF0` | `visibility_render_objects_compute_lod_transparency` / `render_object_get_object_render_info` |
| `0x140969190` / `0x14096AB10` / `0x140969570` / `0x140968510` / `0x140968860` / `0x14096A8E0` | `c_lightmap_shadows_view__render` / `__submit_visibility_and_render` / `__render_ambient` / `__compute_visibility` / `__object_shadow_visible` / `__setup_camera` |
| `0x140993E20` / `0x140993E90` / `0x140728680` | `c_dynamic_cubemap_sample__search_for_cubemap_sample` / `__search_for_cubemap_sample_in_cluster` / †`scenario_build_cluster_cubemaps` |
| `0x140504580` / `0x140502CA0` / `0x140506920` / `0x1405069C0` | †`structure_bsp_build_decorator_runtime_data` / †`decorator_runtime_placement_pack` / †(decorator + cubemap build on BSP load) / †(structure objects + cluster data on BSP load) |
| `0x1404E65F0` / `0x1404EB7A0` / `0x1404E7650` | †`scenario_structure_objects_synchronize` and its update / add passes |
| `0x140646FB0` / `0x14064DF70` | `c_decal_system__add_cluster_to_pvs` / `c_decal_system__place` |
| `0x140B696B0` / `0x140B6B7D0` / `0x1409660E0` / `0x1409659D0` / `0x140967C40` | `light_new_from_scenario` / `lights_add_structure_bsp_marker_lights` / `c_lights_view__render` / `__fade_and_process_highest_priority_visible_lights` / `__submit_light_draw_list_to_shader` |
| `0x140AB2670` / `0x140EA4050` / `0x140D6BC10` / `0x140E490E0` / `0x140D83FE0` | †(object effect attachments, tchou hack) / `get_wind_definition` / `ai_place` / `squads_create_for_new_map` / `flocks_initialize_for_new_structure_bsp` |
| `0x1402F9680` / `0x1402F7BF0` / `0x1404E5520` / `0x1404EEB70` / `0x1404EFFC0` / `0x1404F0140` / `0x1404F07A0` | `scenario_load` / (zone-set BSP load) / †`scenario_postprocess` / †`scenario_load_resources` / †`scenario_load_resource` / †(copy resource blocks) / †(build index remap) |
| `0x140356480` / `0x140357DC0` / `0x1403561C0` | `tag_load` (internal) / `tag_postprocess` / `tag_load_children` |
