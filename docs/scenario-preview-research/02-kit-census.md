# Round 0: kit census — what shipped levels contain

2026-12-09. A read-only count of what the six MCC editing kits hold for a level, to budget memory, load time and
draw counts for the scenario preview. Every number is `[tag]` in the README's sense (seen in kit tags); the method
tags below say which call produced it. Nothing here was read from a disassembly, so nothing says what the game
*does* with a block.

## 0. Method, corpus, markers

| kit (tags root under `~/Halo`) | tag files `[list]` | `.scenario` | `.scenario_structure_bsp` | lightmap tags |
|---|---|---|---|---|
| `haloce_mcc/tags` | 11,538 | 59 | 96 | none: the sbsp references a `.bitmap` |
| `halo2_mcc/tags` | 28,716 | 68 | 105 | 111 `.scenario_structure_lightmap` |
| `halo3_mcc/tags` | 57,419 | 49 | 143 | 46 `.scenario_lightmap`, 134 `.scenario_lightmap_bsp_data` |
| `halo3odst_mcc/tags` | 56,389 | 61 | 219 | 52 and 207 |
| `haloreach_mcc/tags` | 62,017 | 50 | 157 | 45 and 145, plus 53 `.scenario_wetness_bsp_data` |
| `halo4_mcc/tags` | 85,634 | 454 | 2,954 | 49 and 422 |
| `halo2amp_mcc` | no tags folder on disk (only `bin/`, `sapien.exe`, the dump scripts, one IDA database) | | | |

Tool: `~/Source/blam-tags/target/release/blam-tag-shell --game <kit>`, read-only subcommands only, run with the
working directory holding a `definitions` link to `Baboon-local/definitions`.

Markers used in table captions:

- `[def]` definition JSON, `definitions/<game>/<group>.json`.
- `[insp]` `inspect --json` (root or one nested path): block counts and field values.
- `[find]` one streaming `find <tags> . --regex --group <g> --field-name <leaf>` pass: every value of a leaf field in every tag of a group.
- `[deps]` `deps --unique --json` (it drops a reference that repeats an earlier one in the same tag).
- `[list]` `list --summary`. `[fs]` file size / existence, resolved as `<tags>/<path>.<group extension>`, case-insensitive.
- `[calc]` arithmetic on the above.

How triangles and vertices were read (no geometry was decoded):

- CE: triangles = sum of `lightmaps[]/materials[]/surface count` `[find]` (equal to the `surfaces` block count `[insp]`); vertices = sum of `lightmaps[]/materials[]/vertex buffers[0]/count`; a "draw batch" is one `lightmaps[]/materials[]` element (one shader within one lightmap page).
- H2: sums of `section info/total vertex count` and `total triangle count` under `clusters[]` and under `instanced geometries definitions[]/render info` `[find]`.
- H3, ODST, Reach, H4: sum of `render geometry/meshes[]/parts[]/index count` / 3 and of `parts[]/budget vertex count` `[find]`. Every mesh that has parts reports `index buffer type` = triangle list. Cluster meshes via `clusters[]/mesh index`, definition meshes via `resource interface/raw_resources[0]/raw_items/instanced geometries definitions[]/mesh index`. Cross-check on `guardian` (H3), `52_ivory_tower_030` (Reach) and `wraparound_000` (H4): identical to the summed block counts of `render geometry/per mesh temporary[]/raw indices` / 3 and `raw vertices` `[insp]`.
- "unique" counts each mesh once. "drawn" counts cluster meshes once and a definition's mesh once per `instanced geometry instances[]/instance definition`: the whole BSP with no culling, no LOD, no imposters. H4 adds, per `external references[]/prefab reference`, the drawn triangles of that prefab's BSP.

Scripts and raw outputs: `/private/tmp/claude-501/s/040677744439/scratchpad/r0-census/` (`bt.py` helpers and cache;
`census_scenarios.py`, `census_sbsp.py`, `census_scenario_detail.py`, `trees.py`, `resources_check.py`,
`lightmap_stats.py`, `zone_sets.py`, `bsp_shader_groups.py`, `closure.py`, `timing.py`, `report_levels.py`,
`report_agg.py`; JSON per kit under `out/`).

Parse time, as a floor for load time `[calc]`: wall time of `inspect <tag>` (parse the whole tag, print the root),
best of 3, warm file cache, one process. Not Baboon's loader; it shows blam-tags parses level tags at 200-600 MB/s.

| kit | largest tag of its kind | MB | seconds | MB/s |
|---|---|---|---|---|
| CE | `levels/a10/a10g.scenario_structure_bsp` | 15.2 | 0.03 | 598 |
| H2 | `scenarios/solo/03a_oldmombasa/earthcity_cine_intro_bsp.scenario_structure_bsp` | 32.9 | 0.09 | 354 |
| H2 | `..._earthcity_cine_intro_bsp_lightmap.scenario_structure_lightmap` | 45.9 | 0.13 | 364 |
| H3 | `levels/multi/s3d_edge/s3d_edge.scenario_structure_bsp` | 161.5 | 0.50 | 321 |
| H3 | `levels/multi/s3d_edge/s3d_edge.scenario_lightmap_bsp_data` | 225.1 | 1.06 | 212 |
| ODST | `levels/atlas/h100/h100_030.scenario_structure_bsp` | 87.9 | 0.28 | 319 |
| Reach | `levels/dlc/condemned/condemned.scenario_structure_bsp` | 183.6 | 0.70 | 261 |
| Reach | `levels/dlc/condemned/condemned.scenario_lightmap_bsp_data` | 211.7 | 1.00 | 211 |
| H4 | `levels/dlc/ca_dropoff/ca_dropoff_bsp01.scenario_structure_bsp` | 129.2 | 0.37 | 350 |
| H4 | `levels/dlc/ca_dropoff/ca_dropoff_bsp01.scenario_lightmap_bsp_data` | 154.1 | 0.49 | 314 |

## 1. Scenario blocks that matter for visuals `[def]`

Names are the definition's, with the `*`, `!`, `^` markup dropped (the shell drops it too). `[xxxx]` is the group a
reference allows. Numbers in brackets are the block's maximum.

**Structure BSPs and their lightmaps**

| game | block | fields per element | where the lightmap is |
|---|---|---|---|
| CE | `structure bsps` (16) | `structure bsp` [sbsp] | in the sbsp: `lightmap bitmaps` [bitm], and `lightmaps[]/bitmap` = page index (-1 = no page) |
| H2 | `structure bsps` (16) | `structure bsp`, `structure lightmap` [ltmp], `flags`, `default sky` | ltmp: `lightmap groups[]` -> `bitmap group` [bitm], `clusters`, `poop definitions`, `instance bucket refs`, `scenery object info`, `lighting environments` |
| H3, ODST | `structure bsps` (16); `structure seams` [stse] | `structure bsp`, `structure design` [sddt], `structure lighting_info` [stli], `default sky`, `default instance fade start/end pixels`, `cubemap bitmap group reference` [bitm], `wind`, `cloned bsp flags` | scenario `new lightmaps` [sLdT] -> `per-pxiel lightmap BSPs[]` and `per-vertex lightmap BSPs[]` -> `lightmap bsp data reference` [Lbsp] -> `lightprobe texture reference`, `dominant light intensity texture reference` [bitm], `clusters`, `instances`, `bsp per-vertex data`, `probes` |
| Reach | `structure bsps` (16); `structure designs` (8) -> `structure design`; `structure seams` | as H3 without `structure design`, plus `local structure bsp`, `local structure lighting_info`, `lightmap setting` struct, `custom gravity scale` | `new lightmaps` -> `lightmap BSP references[]` -> `lightmap bsp data reference` [Lbsp], `wetness bsp reference` [wetn]; Lbsp -> `faux sh3 texture reference`, `light direction texture reference`, `light intensity texture reference` |
| H4 | `structure bsps` (32); `structure designs` (8) | `structure bsp`, `local structure bsp`, `structure metadata` [smet], `default sky`, `bsp specific cubemap` [bitm], `wind`, `authored light probe` and `vehicle authored light probe` [aulp], `max shadow count scale`, `decorator sunlight minimum`, `volumetric light shaft settings`, `floating shadow settings`, `lightmap setting`. The sbsp itself holds `structure lighting_info` [stli] | `new lightmaps` -> `lightmap BSP references[]` -> Lbsp (+ wetness) -> `hybrid probe data per-pixel color`, `... direction`, `... analytic`, `... overlay micro`, `... overlay macro`, `... refinement dxt3a`, `hybrid vMF probe data per-vertex 565`, `... lite 565` |

**Skies.** CE `skies` (8) -> `sky` [sky ]. H2 `skies` (32) -> `sky` [sky ]. H3, ODST `skies` (32) -> `sky` [scen],
`name`, `active on bsps`. Reach, H4 add `cloud scale`, `cloud speed`, `cloud direction`, `cloud texture` [bitm].

**Object placements and palettes** (maximum elements; palette maximum in brackets). Every placement element has
`type` (palette index), `name`, then the object datum (position, rotation, scale from H2 on, BSP policy, variant and
so on).

| block (palette) | CE | H2 | H3 | ODST | Reach | H4 |
|---|---|---|---|---|---|---|
| `scenery` (`scenery palette`) | 2000 (256) | 2000 (256) | 2000 (256) | 2000 (256) | 2000 (256) | 2000 (256) |
| `bipeds` (`biped palette`) | 128 (256) | 128 (256) | 256 (256) | 256 (256) | 256 (256) | 256 (256) |
| `vehicles` (`vehicle palette`) | 256 (256) | 256 (256) | 256 (256) | 256 (256) | 256 (256) | 256 (256) |
| `equipment` (`equipment palette`) | 256 (256) | 256 (256) | 256 (256) | 256 (256) | 256 (256) | 256 (256) |
| `weapons` (`weapon palette`) | 128 (256) | 128 (256) | 128 (256) | 128 (256) | 128 (256) | 128 (256) |
| `machines` (`machine palette`) | 400 (256) | 400 (256) | 600 (256) | 600 (256) | 400 (256) | 400 (256) |
| `terminals` (`terminal palette`) | - | - | 20 (256) | 20 (256) | 20 (256) | 20 (256) |
| `arg devices` (`arg device palette`) | - | - | - | 32 (256) | - | - |
| `controls` (`control palette`) | 100 (256) | 100 (256) | 100 (256) | 100 (256) | 100 (256) | 100 (256) |
| `light fixtures` (`light fixtures palette`) | 500 (256) | 500 (256) | - | - | - | - |
| `sound scenery` (`sound scenery palette`) | 256 (256) | 256 (256) | 512 (256) | 512 (256) | 512 (256) | 512 (256) |
| `giants` (`giant palette`) | - | - | 32 (256) | 32 (256) | 32 (256) | 32 (256) |
| `effect scenery` (`effect scenery palette`) | - | - | 512 (256) | 512 (256) | 512 (256) | 512 (256) |
| `light volumes` (`light volumes palette`) | - | 500 (256) | 500 (256) | 500 (256) | 500 (256) | - |
| `crates` (`crate palette`) | - | 1024 (256) | 1536 (256) | 1536 (256) | 1536 (256) | 1536 (256) |
| `creatures` (`creature palette`) | - | 128 (256) | 128 (256) | 128 (256) | 128 (256) | 128 (256) |
| `dispensers` (`dispenser palette`) | - | - | - | - | - | 40 (256) |
| `spawners` (`spawner palette`) | - | - | - | - | - | 128 (256) |
| `decals` | 65536 | 65536 | 65536 | 65536 | 65536 | 65536 |
| `decal palette` | 128 | 128 | 2048 | 2048 | 128 | 128 |
| `cubemaps` | - | - | 1024 | 1024 | 1024 | 1024 |
| `airprobes` | - | - | 512 | 512 | 512 | 4096 |
| `skies` | 8 | 32 | 32 | 32 | 32 | 32 |
| `structure bsps` | 16 | 16 | 16 | 16 | 16 | 32 |
| `zone sets` | - | - | 48 | 48 | 48 | 64 |
| `flocks` | - | 20 | 50 | 50 | 50 | 50 |
| `squads` | - | 335 | 335 | 512 | 256 | 256 |
| `encounters` | 128 | - | - | - | - | - |

Objects that are not placement blocks but still appear in a level: CE `netgame equipment` -> `item collection`
[itmc], `starting equipment`, `encounters` + `actor palette`; H2 `netgame equipment`, `squads` + `character palette`;
H3 on `squads` + `character palette`, `flocks` + `flock palette` [flck] + `creature palette`, and the Forge palettes
(H3, ODST `mv vehicle/weapon/equipment/scenery/teleporters/goals/spawners palette`; Reach, H4 `map variant palettes`,
`multiplayer object types` [motl]).

**Decorators and detail objects**

- CE: no decorators. `detail object collection palette` (32) -> `name` [dobc]; the instances are in the sbsp, `detail objects[0]` -> `cells`, `instances`, `counts`, `z reference vectors`.
- H2: scenario `decorators` (1, `decorator_placement_definition_block`): `grid origin`, `cell count per dimension`, `cache blocks[]` -> `cache block data[0]` -> `placements`, `decal vertices/indices`, `sprite vertices/indices`; `groups[]` (`decorator set`, `decorator_type`, `shader index`, `cluster`, `cache block`, `decorator count`, vertex/index ranges); `cells`; `decals`. `decorator palette` (32) -> `decorator set` [DECR]. The sbsp has the same `decorators` block and a `decorators` [DECP] reference.
- H3, ODST, Reach, H4: scenario `decorators` (1, `scenario_decorator_block`): `brush` struct, `decorator count`, `palette[]`, `sets[]` (64; Reach and H4 48) -> `decorator set` [dctr], `placements[]` (262144: `position`, `type index`, `motion scale`, `ground tint`, `rotation`, `scale`, `tint color`, `original point/normal`, `editor bound to bsp`). The sbsp has `decorator sets`, `decorator instance buffer` and `clusters[]/decorator groups`.

**Decals.** `decals` -> CE, H2 `decal type` (palette index), `yaw`, `pitch`, `position`; H3 on `decal palette index`,
`rotation`, `position`, `scale` (H4 `scale x`, `scale y`, `cull angle`, `manual bsp flags`). `decal palette` ->
`reference` [CE, H2: deca; H3 on: decs]. The sbsp has `runtime decals`; Reach and H4 sbsps add `preplaced decal sets`,
`preplaced decals`, `preplaced decal geometry`.

**Lights**

- CE: `light fixtures` + `light fixtures palette` [lifi] (colour, intensity, falloff and cutoff angle per placement); sbsp `lens flares` -> `lens flare` [lens], `lens flare markers`; per-batch `ambient color`, `distant light 0/1`, `shadow vector/color` in `lightmaps[]/materials[]`.
- H2: `light volumes` + `light volumes palette` [ligh] (placement carries `light data`: type, lightmap type, field of view, falloff and cutoff distance); `structure bsp lighting` (16) -> `bsp`, `lighting points`; `global lighting` [gldf].
- H3, ODST, Reach: `light volumes` + palette [ligh]; per BSP the `.scenario_structure_lighting_info` -> `generic light definitions`, `generic light instances` (Reach adds `user control` [ligh], `gel reference` [bitm], `lens flare reference` [lens], `screen space light shader override`); `cinematic lighting palette` [nclt]; `airprobes`.
- H4: no `light volumes`. stli (referenced by the sbsp) -> `generic light definitions`, `generic light instances`, `cinematic light instances`, `Sun Intensity Multiplier`; scenario `scenario attached effects` [effe], `scenario attached lens flares` [lens], `scenario attached light cones` [licn], `scriptable light rigs` [lrig], `airprobes`, `cinematic lighting palette`.

**Cubemaps.** H3, ODST `cubemaps` (1024: `cubemap position`, `cubemap resolution`) plus the per-BSP
`cubemap bitmap group reference`; sbsp `clusters[]/cluster cubemaps`, instance `cubemap 0/1 bitmap index`. Reach adds
`name`, `manual bsp flags`, `reference points`. H4 keeps the `cubemaps` block and has `bsp specific cubemap` per BSP.

**Atmosphere, fog, weather, camera effects**

- CE: all in the sbsp: `fog planes`, `fog regions`, `fog palette` -> `fog` [fog ], `weather palette` -> `particle system` [rain], `wind` [wind], `weather polyhedra`.
- H2: `atmospheric fog palette` (127, inline colours and distances, `patchy fog` [fpch], `mixers`), `planar fog palette` (127) -> `planar fog` [fog ], `weather palette` (32) -> `weather system` [weat], `wind`; `screen effect references` (16) -> `screen effect` [egor]; `interpolators`; sbsp `fog planes`, `weather polyhedra`, `water definitions`, and per cluster `scenario sky index`, `scenario atmospheric fog index`, `planar fog designator`, `weather`.
- H3, ODST: `atmosphere` (32: `name`, `Atmosphere Setting Index`) with `atmospheric` [skya]; `camera fx palette` (64) -> `cluster camera_fx tag` [cfxs] and exposure/bloom overrides; `camera effects` [cfxs]; `global screen effect` [sefc]; `screen effect references` [egor]; `weather palette` (wind only); `chocalate mountain` [chmt]; `cortana effects`; `interpolators`. Per cluster: `scenario sky index`, `atmosphere index`, `camera fx index`, `weather`.
- Reach: `atmosphere` -> `atmosphere` [fogg]; `atmosphere globals` [atgf]; `old atmosphere` [skya]; `atmosphere dumplings` (100), `weather dumplings` (100); `weather palette` -> `rain` [rain]; `camera fx palette`, `camera effects`, `global screen effect`, `global ssao` [ssao]; `neuticles` (100) + `neuticle palette` [cpem]; `interpolators` [sirp]; `chocalate mountain`.
- H4: as Reach without `old atmosphere` and `chocalate mountain`.

**Zone sets.** CE, H2: none (`bsp switch trigger volumes`; H2 also `bsp transition volumes`). H3, ODST, Reach
`zone sets` (48): `name`, `bsp zone flags`, `required designer zones`, `forbidden designer zones`, `cinematic zones`;
`designer zones` (32); `zone set switch trigger volumes`. H4 `zone sets` (64) adds `structure design zone flags`,
`streaming_reference_tag` [SDzs], `budget overrides`, `sky clear color`; `designer zones` (64).

**Child scenarios, resources, layers.** CE `child scenarios` (16) -> `child scenario` [scnr]. H2 `@child scenarios`
(never used) and `scenario resources[0]` -> `references[]`, `script source[]`, `ai resources[]`. H3, ODST, Reach
`scenario resources[0]` -> `new split resources[0]` -> one reference per kind (`scenery resource`, `biped resource`,
`vehicle resource`, `equipment resource`, `weapon resource`, `sound scenery resource`, `light resource`,
`device resource`, `effect scenery`, `decal resource`, `cluster data resource`, `creature resource`,
`structure lighting resource`, `decorator resource`, `sky reference resource`, `cubemap reference resource`, and so on)
plus per-BSP resource blocks; `editor folders`. H4: `child scenarios` (16) -> `tag` [scnr]; no `scenario resources`
block.

## 2. Three levels per game

Columns: sizes `[fs]`; block counts `[insp]`; triangles, vertices, parts `[find]`+`[calc]` (section 0); lights =
`generic light definitions / generic light instances` of the BSP's lighting-info tag `[insp]`; bitmap shapes
`[insp]` of the `bitmaps` block. Palette sizes are block counts, not unique tags. Halo 4 and Halo CE placement counts
are summed over the level's child-scenario tree.

### Halo CE: `levels/test/beavercreek/beavercreek`, `levels/a10/a10`, `levels/c10/c10`

Per BSP:

| level | BSP | MB | clusters | lightmap groups | draw batches | tris | verts | detail objects | lightmap bitmap tag MB | lightmap pages (r5g6b5) |
|---|---|---|---|---|---|---|---|---|---|---|
| beavercreek | beavercreek | 1.0 | 29 | 13 | 67 | 3317 | 4240 | 0 | 0.2 | 12 pages, max 256x128 |
| a10 | a10a | 10.8 | 33 | 31 | 181 | 40946 | 67329 | 0 | 1.3 | 30 pages, max 256² |
| a10 | a10b | 14.4 | 35 | 39 | 243 | 54908 | 89541 | 0 | 1.9 | 38 pages, max 256² |
| a10 | a10c | 10.6 | 35 | 37 | 240 | 40642 | 66203 | 0 | 1.5 | 36 pages, max 256² |
| a10 | a10d | 9.6 | 38 | 39 | 244 | 36544 | 60002 | 0 | 1.3 | 38 pages, max 256² |
| a10 | a10e | 13.6 | 49 | 51 | 276 | 52128 | 86263 | 0 | 1.9 | 50 pages, max 256² |
| a10 | a10f | 15.0 | 50 | 48 | 284 | 56668 | 94889 | 0 | 1.7 | 47 pages, max 256² |
| a10 | a10g | 15.2 | 58 | 55 | 317 | 57532 | 96903 | 0 | 2.1 | 54 pages, max 256² |
| a10 | a10_space | 2.4 | 1 | 8 | 55 | 8190 | 13231 | 0 | 1.6 | 7 pages, max 512² |
| a10 | x10hangar | 4.7 | 2 | 10 | 26 | 17216 | 28651 | 0 | 1.6 | 9 pages, max 256² |
| c10 | c10_exteriora | 7.1 | 98 | 38 | 116 | 22774 | 27520 | 19710 | 4.2 | 37 pages, max 1024² |
| c10 | c10_interiora | 8.3 | 57 | 40 | 399 | 28282 | 49668 | 0 | 5.2 | 39 pages, max 1024² |
| c10 | c10_interiorb | 8.9 | 74 | 44 | 526 | 30148 | 52857 | 0 | 2.9 | 43 pages, max 256² |
| c10 | c10_interiorc | 7.9 | 73 | 57 | 419 | 26406 | 46798 | 0 | 3.1 | 56 pages, max 256² |
| c10 | c10_interiord | 9.9 | 97 | 53 | 566 | 33312 | 58982 | 0 | 4.0 | 52 pages, max 256² |
| c10 | c10_exteriorb | 6.1 | 46 | 19 | 73 | 19602 | 22732 | 25703 | 1.1 | 18 pages, max 256² |

Per level:

| | `beavercreek` | `a10` | `c10` |
|---|---|---|---|
| scenario tag MB (child scenarios) | 0.4 (0) | 2.4 (4) | 1.8 (2) |
| BSPs | 1 | 9 | 6 |
| sbsp MB | 1.0 | 96.2 | 48.1 |
| clusters | 29 | 301 | 445 |
| draw batches | 67 | 1866 | 2099 |
| triangles / vertices | 3317 / 4240 | 364774 / 603012 | 160524 / 258557 |
| detail object instances | 0 | 0 | 45413 |
| lens flare markers / fog planes (sbsp) | 0 / 1 | 7259 / 1 | 99 / 2 |
| lightmap bitmap tags MB (pixels MB) | 0.2 (0.1) | 14.9 (10.6) | 20.5 (15.2) |
| skies: block elements / unique tags | 1 / 1 | 2 / 2 | 1 / 1 |
| `scenery` (palette) | 30 (9) | 280 (46) | 1529 (65) |
| `bipeds` (palette) | 0 (0) | 107 (19) | 95 (14) |
| `vehicles` (palette) | 0 (0) | 56 (18) | 7 (3) |
| `equipment` (palette) | 0 (0) | 32 (5) | 47 (6) |
| `weapons` (palette) | 0 (0) | 29 (2) | 46 (7) |
| `machines` (palette) | 0 (0) | 245 (23) | 143 (16) |
| `controls` (palette) | 0 (0) | 0 (0) | 13 (2) |
| `light fixtures` (palette) | 0 (0) | 0 (0) | 165 (3) |
| `sound scenery` (palette) | 8 (1) | 39 (7) | 51 (4) |
| **all object placements** | **38** | **788** | **2096** |
| `decals` (`decal palette`) | 8 (4) | 424 (37) | 2061 (26) |
| `detail object collection palette` | 0 | 0 | 2 |
| `netgame equipment` | 36 | 0 | 0 |
| `encounters` | 0 | 39 | 39 |
| `actor palette` | 0 | 18 | 34 |

Skies: beavercreek `beavercreek sky.sky`; a10 `space.sky`, `space_x10.sky`; c10 `swamp atmosphere.sky`. a10's own tag
holds 602 of the 788 placements; the rest are in its children `x10`, `x20`, `x30` (cinematics) and `a10_scavenger`.
CE has no zone sets, cubemaps or decorators.

### Halo 2: `scenarios/multi/lockout/lockout`, `scenarios/solo/07a_highcharity/07a_highcharity`, `scenarios/multi/halo/coagulation/coagulation`

Per BSP:

| level | BSP | MB | clusters | IG defs | IG inst | materials | tris unique | verts unique | tris drawn | lightmap tag MB | lightmap pages (a8r8g8b8); pixel MB |
|---|---|---|---|---|---|---|---|---|---|---|---|
| lockout | lockout | 3.9 | 16 | 13 | 75 | 54 | 8393 | 11701 | 14463 | 3.2 | 65 pages, max 512x1024; 12.5 |
| 07a_highcharity | high_0 | 11.9 | 47 | 34 | 81 | 182 | 34212 | 42624 | 38034 | 14.5 | 124 pages, max 512x1024; 23.9 |
| 07a_highcharity | high_1 | 15.8 | 73 | 7 | 85 | 304 | 47684 | 60656 | 55598 | 20.6 | 158 pages, max 256x512; 13.7 |
| 07a_highcharity | high_2 | 19.8 | 122 | 19 | 97 | 297 | 59558 | 74616 | 68516 | 25.3 | 216 pages, max 256x512; 17.1 |
| 07a_highcharity | high_3 | 17.0 | 68 | 66 | 321 | 320 | 51485 | 58246 | 78379 | 21.8 | 378 pages, max 256x512; 28.2 |
| 07a_highcharity | high_3b | 17.3 | 68 | 64 | 313 | 259 | 53059 | 59305 | 79688 | 22.2 | 368 pages, max 256x512; 27.4 |
| 07a_highcharity | high_4 | 17.4 | 100 | 35 | 147 | 332 | 49447 | 63740 | 61937 | 18.7 | 227 pages, max 512x1024; 107.2 |
| 07a_highcharity | high_5 | 8.6 | 20 | 15 | 45 | 160 | 24305 | 32253 | 28223 | 9.7 | 59 pages, max 512²; 12.1 |
| 07a_highcharity | gravemind | 1.5 | 1 | 0 | 0 | 13 | 3305 | 3922 | 3305 | 0.9 | 1 pages, max 512x1024; 6.5 |
| coagulation | coagulation | 4.5 | 48 | 22 | 63 | 85 | 14622 | 14934 | 18388 | 3.9 | 105 pages, max 1024²; 81.9 |

Per level:

| | `lockout` | `07a_highcharity` | `coagulation` |
|---|---|---|---|
| scenario tag MB (child scenarios) | 0.2 (0) | 9.4 (0) | 3.3 (0) |
| BSPs | 1 | 8 | 1 |
| sbsp MB | 3.9 | 109.1 | 4.5 |
| clusters | 16 | 499 | 48 |
| IG definitions / instances | 13 / 75 | 240 / 1089 | 22 / 63 |
| material slots (sum over BSPs) | 54 | 1867 | 85 |
| triangles unique / drawn | 8393 / 14463 | 323055 / 413680 | 14622 / 18388 |
| vertices unique | 11701 | 395362 | 14934 |
| water definitions / fog planes (sbsp) | 0 / 1 | 3 / 5 | 1 / 0 |
| lightmap tags MB | 3.2 | 133.7 | 3.9 |
| lightmap bitmap pixels MB | 12.5 | 236.1 | 81.9 |
| skies: block elements / unique tags | 1 / 1 | 16 / 8 | 1 / 1 |
| `scenery` (palette) | 5 (11) | 537 (53) | 11 (12) |
| `bipeds` (palette) | 0 (0) | 40 (21) | 0 (0) |
| `vehicles` (palette) | 0 (1) | 7 (5) | 0 (0) |
| `equipment` (palette) | 0 (0) | 99 (2) | 0 (0) |
| `weapons` (palette) | 0 (0) | 15 (13) | 0 (0) |
| `machines` (palette) | 0 (0) | 206 (19) | 0 (0) |
| `controls` (palette) | 0 (0) | 1 (2) | 0 (0) |
| `sound scenery` (palette) | 4 (5) | 43 (8) | 22 (6) |
| `light volumes` (palette) | 1 (3) | 8 (9) | 21 (6) |
| `crates` (palette) | 15 (2) | 240 (8) | 2 (1) |
| `creatures` (palette) | 0 (0) | 0 (1) | 0 (0) |
| **all object placements** | **25** | **1196** | **56** |
| decorator placements (`decorator palette`) | 0 (0) | 5020 (5) | 16951 (2) |
| `decals` (`decal palette`) | 0 (0) | 43 (18) | 0 (0) |
| `netgame equipment` | 32 | 0 | 61 |
| `squads` | 0 | 251 | 0 |
| `character palette` | 0 | 27 | 0 |
| `weather palette` | 1 | 0 | 0 |
| `planar fog palette` | 1 | 6 | 0 |
| `flocks` | 0 | 5 | 0 |
| `screen effect references` | 0 | 1 | 0 |

Zero in all three: `light fixtures`, `atmospheric fog palette`. Each BSP pairs with one ltmp of one lightmap group;
in the group, `clusters` / `poop definitions` / `instance bucket refs` equal the BSP's clusters / IG definitions /
IG instances (lockout 16 / 13 / 75), and `scenery object info` lists lightmapped scenery (high_0: 52). Coagulation's
16,951 decorator placements sit in 157 `cache blocks` with 57,980 sprite vertices `[insp]`. Skies are `.sky` tags;
07a has 8 distinct ones.

### Halo 3: `levels/multi/guardian/guardian`, `levels/solo/040_voi/040_voi`, `levels/multi/riverworld/riverworld`

Per BSP:

| level | BSP | MB | clusters | IG defs | IG inst | materials | tris unique | verts unique | tris drawn | lights def/inst | lightmap tag MB | lightmap bitmaps: count: main map; pixel MB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| guardian | guardian | 17.4 | 26 | 212 | 479 | 88 | 65988 | 76802 | 115250 | 46 / 55 | 14.6 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_000 | 36.5 | 9 | 173 | 1183 | 145 | 168878 | 223237 | 566216 | 3 / 201 | 53.4 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_010 | 20.8 | 12 | 150 | 680 | 109 | 94566 | 126532 | 248641 | 3 / 14 | 28.6 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_020 | 13.9 | 4 | 116 | 1078 | 125 | 59857 | 79962 | 304584 | 4 / 51 | 25.4 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_030 | 20.8 | 14 | 150 | 679 | 109 | 94588 | 126557 | 248591 | 3 / 14 | 28.6 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_040 | 29.5 | 9 | 140 | 745 | 158 | 129886 | 161145 | 284389 | 3 / 36 | 35.0 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_050 | 9.4 | 7 | 20 | 124 | 57 | 50958 | 61747 | 148218 | 0 / 0 | 15.3 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_060 | 18.8 | 17 | 121 | 881 | 106 | 84205 | 121339 | 245857 | 5 / 25 | 25.5 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_070 | 24.4 | 32 | 130 | 1203 | 137 | 112124 | 139194 | 619883 | 7 / 58 | 46.6 | 2: 1024²×8 dxt5; 10.0 |
| 040_voi | 040_bsp_080 | 0.1 | 1 | 0 | 0 | 1 | 12 | 24 | 12 | 0 / 0 | 0.1 | 2: 4²×8 dxt5; 0.0 |
| riverworld | riverworld | 14.1 | 26 | 76 | 262 | 64 | 61500 | 63034 | 124627 | 8 / 16 | 13.2 | 2: 1024²×8 dxt5; 10.0 |

Per level:

| | `guardian` | `040_voi` | `riverworld` |
|---|---|---|---|
| scenario tag MB (child scenarios) | 0.7 (0) | 11.7 (0) | 2.3 (0) |
| BSPs | 1 | 9 | 1 |
| sbsp MB | 17.4 | 174.2 | 14.1 |
| clusters | 26 | 105 | 26 |
| IG definitions / instances | 212 / 479 | 1000 / 6573 | 76 / 262 |
| material slots (sum over BSPs) | 88 | 947 | 64 |
| triangles unique / drawn | 65988 / 115250 | 795074 / 2666391 | 61500 / 124627 |
| vertices unique | 76802 | 1039737 | 63034 |
| parts drawn (clusters + per instance) | 1322 | 15408 | 599 |
| lightmap tags MB | 14.6 | 258.3 | 13.2 |
| lightmap bitmap pixels MB | 10.0 | 80.0 | 10.0 |
| lights in lighting_info: definitions / instances | 46 / 55 | 28 / 399 | 8 / 16 |
| zone sets (most BSPs in one set) | 1 (1) | 19 (8) | 1 (1) |
| skies: block elements / unique tags | 1 / 1 | 1 / 1 | 1 / 1 |
| `scenery` (palette) | 76 (25) | 203 (43) | 143 (26) |
| `bipeds` (palette) | 0 (0) | 63 (9) | 0 (0) |
| `vehicles` (palette) | 0 (4) | 8 (13) | 12 (9) |
| `equipment` (palette) | 12 (13) | 70 (10) | 32 (10) |
| `weapons` (palette) | 20 (18) | 38 (18) | 42 (14) |
| `machines` (palette) | 0 (0) | 70 (15) | 0 (0) |
| `controls` (palette) | 0 (0) | 18 (4) | 0 (0) |
| `sound scenery` (palette) | 0 (0) | 177 (8) | 77 (12) |
| `giants` (palette) | 0 (0) | 1 (1) | 0 (0) |
| `effect scenery` (palette) | 3 (2) | 38 (34) | 0 (0) |
| `light volumes` (palette) | 0 (0) | 4 (4) | 0 (0) |
| `crates` (palette) | 83 (51) | 1029 (75) | 82 (33) |
| `creatures` (palette) | 0 (3) | 0 (4) | 0 (4) |
| **all object placements** | **194** | **1719** | **388** |
| decorator placements | 6548 | 60946 | 25971 |
| `decals` (`decal palette`) | 237 (8) | 1493 (115) | 229 (13) |
| `cubemaps` | 26 | 92 | 55 |
| `airprobes` | 0 | 75 | 0 |
| `atmosphere` | 0 | 2 | 0 |
| `camera fx palette` | 0 | 2 | 0 |
| `flocks` | 6 | 20 | 6 |
| `squads` | 0 | 162 | 0 |
| `character palette` | 0 | 22 | 0 |
| `cinematics` | 0 | 5 | 0 |

Zero in all three: `terminals`, `weather palette`. Each per-pixel Lbsp references two bitmaps: `lightprobe texture
reference` (an 8-layer DXT5 array, 1024² in every full-size BSP) and `dominant light intensity texture reference`
(2 layers, same size). Every `per-vertex lightmap BSPs` reference (`<bsp>_per_vertex_all`) is absent from the kit:
1, 9 and 1 here. The scenario_lightmap tag itself is at most 0.1 MB and holds `airprobes` 75, `scenery probes` 200,
`device machine probes` 69 for 040_voi. Per-BSP cubemap bitmaps: guardian 26 cube maps up to 128² DXT5 (0.3 MB);
040_voi 96 in 8 tags (4.1 MB); riverworld 55 (6.8 MB). Skies are `.scenery` tags (one each).
Guardian's four decorator sets hold 2863 + 175 + 3479 + 31 = 6548 placements, equal to `decorators[0]/decorator count`.

### Halo 3: ODST: `levels/multi/guardian/guardian` (the kit's copy of the Halo 3 map), `levels/atlas/h100/h100`, `levels/atlas/l200/l200`

Per BSP:

| level | BSP | MB | clusters | IG defs | IG inst | materials | tris unique | verts unique | tris drawn | lights def/inst | lightmap tag MB | lightmap bitmaps: count: main map; pixel MB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| guardian | guardian | 22.7 | 25 | 212 | 479 | 88 | 65990 | 76808 | 115252 | 46 / 55 | 14.7 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_000 | 42.8 | 68 | 275 | 1775 | 181 | 146629 | 200955 | 407911 | 0 / 0 | 43.4 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_030 | 87.9 | 92 | 495 | 1583 | 140 | 273349 | 416467 | 475877 | 0 / 0 | 72.1 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_040 | 47.0 | 95 | 236 | 735 | 140 | 132722 | 210277 | 226854 | 0 / 0 | 35.1 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_050 | 59.3 | 112 | 254 | 809 | 151 | 173089 | 270407 | 281603 | 0 / 0 | 46.7 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_060 | 45.5 | 81 | 221 | 644 | 150 | 138093 | 218324 | 208590 | 0 / 0 | 33.6 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_080 | 78.4 | 93 | 464 | 1496 | 145 | 255146 | 387993 | 439288 | 0 / 0 | 66.6 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_090 | 42.8 | 67 | 273 | 1781 | 179 | 146637 | 201049 | 410411 | 0 / 0 | 43.7 | 2: 1024²×8 dxt5; 10.0 |
| h100 | h100_100 | 21.8 | 22 | 140 | 309 | 119 | 60010 | 95499 | 87438 | 0 / 0 | 15.8 | 2: 768²×8 dxt5; 5.6 |
| h100 | h100_shared | 40.6 | 14 | 90 | 121 | 88 | 131070 | 196431 | 138398 | 0 / 0 | 32.3 | 2: 512²×8 dxt5; 2.5; +pv tag 19.0 |
| h100 | h100_oni | 31.8 | 3 | 105 | 217 | 97 | 110773 | 165468 | 147185 | 0 / 0 | 27.6 | 2: 512²×8 dxt5; 2.5; +pv tag 41.8 |
| h100 | h100_shaft | 0.9 | 1 | 8 | 49 | 26 | 1666 | 2502 | 5550 | 0 / 0 | 0.5 | 2: 1024²×8 dxt5; 10.0; +pv tag 3.6 |
| l200 | l200_000 | 58.8 | 28 | 378 | 1031 | 122 | 225919 | 266030 | 400790 | 0 / 0 | 56.1 | 2: 1024²×8 dxt5; 10.0; +pv tag 24.9 |
| l200 | l200_002 | 49.3 | 79 | 162 | 1002 | 111 | 219954 | 238972 | 540865 | 0 / 0 | 58.9 | 2: 1024²×8 dxt5; 10.0 |
| l200 | l200_004 | 43.7 | 140 | 104 | 1095 | 108 | 179353 | 225888 | 577274 | 0 / 0 | 58.6 | 2: 1024²×8 dxt5; 10.0; +pv tag 43.1 |
| l200 | l200_006 | 37.5 | 42 | 105 | 596 | 119 | 147388 | 190016 | 283144 | 0 / 0 | 37.5 | 2: 1024²×8 dxt5; 10.0 |
| l200 | l200_010 | 37.1 | 29 | 147 | 1227 | 94 | 153162 | 182802 | 499432 | 1 / 24 | 55.8 | 2: 1024²×8 dxt5; 10.0; +pv tag 27.1 |
| l200 | l200_020 | 34.4 | 14 | 248 | 745 | 144 | 131362 | 179340 | 279426 | 6 / 21 | 54.6 | 2: 1024²×8 dxt5; 10.0; +pv tag 35.2 |
| l200 | l200_040 | 68.6 | 144 | 170 | 2103 | 129 | 269139 | 342510 | 846742 | 0 / 0 | 95.2 | 2: 1024²×8 dxt5; 10.0 |
| l200 | l200_050 | 4.2 | 1 | 27 | 176 | 29 | 15080 | 18415 | 49185 | 0 / 0 | 6.4 | 2: 384²×8 dxt5; 1.4 |
| l200 | l200_060 | 36.5 | 12 | 221 | 756 | 112 | 145607 | 160120 | 266786 | 1 / 8 | 34.9 | 2: 512²×8 dxt5; 2.5 |

("+pv tag" = a `per-vertex lightmap BSPs` Lbsp that exists for that BSP index, with its MB; it references no bitmap.)

Per level:

| | `guardian` | `h100` | `l200` |
|---|---|---|---|
| scenario tag MB (child scenarios) | 0.7 (0) | 45.2 (0) | 11.3 (0) |
| BSPs | 1 | 11 | 9 |
| sbsp MB | 22.7 | 498.7 | 370.0 |
| clusters | 25 | 648 | 489 |
| IG definitions / instances | 212 / 479 | 2561 / 9519 | 1562 / 8731 |
| material slots (sum over BSPs) | 88 | 1416 | 968 |
| triangles unique / drawn | 65990 / 115252 | 1569184 / 2829105 | 1486964 / 3743644 |
| vertices unique | 76808 | 2365372 | 1804093 |
| parts drawn (clusters + per instance) | 1318 | 35836 | 20945 |
| lightmap tags MB | 14.7 | 481.9 | 588.5 |
| lightmap bitmap pixels MB | 10.0 | 90.6 | 73.9 |
| lights in lighting_info: definitions / instances | 46 / 55 | 0 / 0 | 8 / 53 |
| zone sets (most BSPs in one set) | 1 (1) | 25 (3) | 12 (3) |
| skies: block elements / unique tags | 1 / 1 | 1 / 1 | 2 / 1 |
| `scenery` (palette) | 76 (25) | 1618 (103) | 153 (24) |
| `bipeds` (palette) | 0 (0) | 76 (7) | 49 (4) |
| `vehicles` (palette) | 0 (4) | 39 (10) | 4 (3) |
| `equipment` (palette) | 12 (13) | 111 (8) | 9 (6) |
| `weapons` (palette) | 20 (18) | 52 (17) | 18 (21) |
| `machines` (palette) | 0 (0) | 594 (62) | 359 (16) |
| `terminals` (palette) | 0 (0) | 6 (7) | 0 (0) |
| `arg devices` (palette) | 0 (0) | 31 (7) | 1 (1) |
| `controls` (palette) | 0 (0) | 30 (9) | 34 (4) |
| `sound scenery` (palette) | 0 (0) | 13 (7) | 379 (29) |
| `effect scenery` (palette) | 3 (2) | 161 (43) | 39 (18) |
| `light volumes` (palette) | 0 (0) | 0 (1) | 20 (14) |
| `crates` (palette) | 83 (51) | 1203 (70) | 570 (47) |
| `creatures` (palette) | 0 (3) | 0 (0) | 0 (0) |
| **all object placements** | **194** | **3934** | **1635** |
| decorator placements | 6548 | 41337 | 0 |
| `decals` (`decal palette`) | 237 (8) | 4913 (171) | 1860 (147) |
| `cubemaps` | 26 | 61 | 67 |
| `airprobes` | 0 | 151 | 127 |
| `atmosphere` | 0 | 4 | 7 |
| `flocks` | 6 | 0 | 0 |
| `squads` | 0 | 369 | 127 |
| `character palette` | 0 | 32 | 36 |
| `cinematics` | 0 | 19 | 4 |

Zero in all three: `giants`, `camera fx palette`, `weather palette`. Per-vertex Lbsps not in the kit: guardian 1 of 1,
h100 8 of 11, l200 5 of 9. Per-BSP cubemap bitmaps: h100 11 referenced, 1 missing, 56 cube maps up to 32² (0.3 MB);
l200 9 tags, 67 cube maps (0.2 MB). h100 keeps at most 3 of its 11 BSPs in one zone set.

### Halo Reach: `levels/multi/52_ivory_tower/52_ivory_tower`, `levels/solo/m50/m50`, `levels/multi/forge_halo/forge_halo`

Per BSP:

| level | BSP | MB | clusters | IG defs | IG inst | materials | tris unique | verts unique | tris drawn | lights def/inst | lightmap tag MB | lightmap bitmaps: count: main map; pixel MB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|
| 52_ivory_tower | 52_ivory_tower_000 | 24.9 | 1 | 193 | 1309 | 74 | 127399 | 151138 | 693449 | 0 / 0 | 30.4 | 2: 256²×3 dxt5; 0.2 |
| 52_ivory_tower | 52_ivory_tower_030 | 20.2 | 24 | 196 | 1131 | 255 | 66870 | 100545 | 260816 | 12 / 400 | 24.0 | 2: 1792²×3 dxt5; 12.2 |
| 52_ivory_tower | 52_ivory_tower_001 | 3.4 | 2 | 6 | 10 | 13 | 9048 | 9584 | 9296 | 0 / 0 | - | none |
| m50 | m50_000 | 41.5 | 6 | 316 | 2165 | 151 | 189946 | 217022 | 749282 | 0 / 0 | 42.7 | 2: 512²×3 dxt5; 1.0 |
| m50 | m50_010 | 48.7 | 14 | 599 | 2935 | 219 | 198853 | 240977 | 763529 | 14 / 165 | 53.3 | 2: 1536²×3 dxt5; 9.0 |
| m50 | m50_020 | 15.3 | 8 | 97 | 752 | 121 | 42919 | 54365 | 202057 | 10 / 154 | 15.4 | 2: 1024²×3 dxt5; 4.0 |
| m50 | m50_030 | 25.4 | 10 | 332 | 2104 | 132 | 91876 | 112301 | 374059 | 27 / 45 | 27.6 | 2: 1024²×3 dxt5; 4.0 |
| m50 | m50_040 | 27.8 | 15 | 216 | 1650 | 143 | 91725 | 114766 | 459489 | 6 / 38 | 31.3 | 2: 1536²×3 dxt5; 9.0 |
| m50 | m50_050 | 34.5 | 13 | 230 | 2335 | 139 | 126176 | 164883 | 599612 | 10 / 192 | 62.4 | 2: 1024²×3 dxt5; 4.0 |
| m50 | m50_060 | 6.2 | 2 | 1 | 40 | 5 | 910 | 1093 | 11518 | 1 / 20 | 0.2 | 2: 256²×3 dxt5; 0.2 |
| m50 | m50_070 | 63.7 | 4 | 748 | 7390 | 195 | 255712 | 331758 | 1573539 | 29 / 598 | 99.5 | 2: 1024²×3 dxt5; 4.0 |
| m50 | m50_080 | 36.0 | 9 | 330 | 3374 | 157 | 118665 | 147447 | 807490 | 18 / 309 | 50.3 | 2: 1024²×3 dxt5; 4.0 |
| m50 | m50_090 | 34.8 | 1 | 396 | 3799 | 132 | 150548 | 150759 | 994445 | 4 / 71 | 48.4 | 2: 1536²×3 dxt5; 9.0 |
| m50 | m50_001 | 25.0 | 8 | 155 | 2330 | 99 | 87075 | 112290 | 709187 | 0 / 0 | 26.7 | 2: 512²×3 dxt5; 1.0 |
| m50 | m50_002 | 13.6 | 3 | 66 | 483 | 55 | 31748 | 36910 | 141712 | 0 / 0 | 9.1 | 2: 512²×3 dxt5; 1.0 |
| m50 | m50_003 | 8.0 | 3 | 11 | 125 | 9 | 11734 | 11682 | 54879 | 1 / 1 | 3.1 | no bitmaps |
| forge_halo | forge_halo | 35.2 | 11 | 126 | 2217 | 106 | 145055 | 111139 | 1040886 | 10 / 41 | 37.3 | 2: 1792²×3 dxt5; 12.2 |
| forge_halo | forge_halo_shared | 4.0 | 1 | 27 | 58 | 30 | 31788 | 24966 | 45620 | 0 / 0 | 4.0 | 2: 512²×3 dxt5; 1.0 |

Per level:

| | `52_ivory_tower` | `m50` | `forge_halo` |
|---|---|---|---|
| scenario tag MB (child scenarios) | 1.1 (0) | 15.4 (0) | 10.7 (0) |
| BSPs | 3 | 13 | 2 |
| sbsp MB | 48.4 | 380.4 | 39.2 |
| clusters | 27 | 96 | 12 |
| IG definitions / instances | 395 / 2450 | 3497 / 29482 | 153 / 2275 |
| material slots (sum over BSPs) | 342 | 1557 | 136 |
| triangles unique / drawn | 203317 / 963561 | 1397887 / 7440798 | 176843 / 1086506 |
| vertices unique | 261267 | 1696253 | 136105 |
| parts drawn (clusters + per instance) | 5197 | 46532 | 2891 |
| lightmap tags MB | 54.4 | 470.0 | 41.3 |
| lightmap bitmap pixels MB | 12.5 | 50.2 | 13.2 |
| lights in lighting_info: definitions / instances | 12 / 400 | 120 / 1593 | 10 / 41 |
| zone sets (most BSPs in one set) | 1 (3) | 18 (13) | 1 (2) |
| skies: block elements / unique tags | 1 / 1 | 2 / 2 | 1 / 1 |
| `scenery` (palette) | 258 (17) | 407 (52) | 19 (20) |
| `bipeds` (palette) | 0 (0) | 24 (3) | 0 (0) |
| `vehicles` (palette) | 0 (0) | 5 (11) | 0 (11) |
| `equipment` (palette) | 10 (5) | 45 (5) | 0 (4) |
| `weapons` (palette) | 17 (14) | 43 (17) | 0 (21) |
| `machines` (palette) | 1 (1) | 87 (14) | 0 (1) |
| `terminals` (palette) | 0 (0) | 2 (2) | 0 (0) |
| `controls` (palette) | 3 (1) | 37 (4) | 0 (1) |
| `sound scenery` (palette) | 122 (10) | 166 (16) | 19 (6) |
| `effect scenery` (palette) | 3 (1) | 94 (20) | 30 (26) |
| `light volumes` (palette) | 0 (0) | 0 (1) | 0 (0) |
| `crates` (palette) | 98 (41) | 196 (43) | 0 (135) |
| `creatures` (palette) | 0 (4) | 0 (5) | 0 (0) |
| **all object placements** | **512** | **1106** | **68** |
| decorator placements | 6695 | 72268 | 134543 |
| `decals` (`decal palette`) | 40 (10) | 2096 (124) | 0 (0) |
| `cubemaps` | 51 | 146 | 25 |
| `airprobes` | 40 | 303 | 129 |
| `atmosphere` | 1 | 2 | 1 |
| `weather palette` | 0 | 1 | 0 |
| `flocks` | 6 | 13 | 0 |
| `squads` | 0 | 245 | 0 |
| `character palette` | 0 | 29 | 0 |
| `cinematics` | 0 | 2 | 0 |

Zero in all three: `giants`, `atmosphere dumplings`, `camera fx palette`, `neuticles`. Each Lbsp references
`light direction texture reference` (2D `dxn_mono_alpha`) and `light intensity texture reference` (3-layer DXT5
array) at the same size; `faux sh3 texture reference` is never set (0 of 167 Lbsps `[insp]`). The multiplayer
map's small third BSP (`52_ivory_tower_001`) has no Lbsp. Every `wetness bsp reference` in these three levels is
absent from the kit (2, 13, 2). Per-BSP cubemap bitmaps: ivory tower 2 referenced, 1 missing, 51 cube maps 32²
a8r8g8b8 (1.6 MB); m50 13 referenced, 1 missing, 145 cube maps (4.4 MB); forge_halo 25 cube maps (0.8 MB).
m50's largest zone set holds all 13 BSPs.

### Halo 4: `levels/multi/wraparound/wraparound`, `environments/solo/m60_rescue/m60_rescue`, `levels/firefight/ff84_temple/ff84_temple`

Per BSP ("prefab tris" = drawn triangles the BSP's prefab references add):

| level | BSP | MB | clusters | IG defs | IG inst | materials | tris unique | verts unique | tris drawn | prefab refs | prefab tris | lights def/inst | lightmap tag MB | lightmap bitmaps: count: main map; pixel MB |
|---|---|---|---|---|---|---|---|---|---|---|---|---|---|---|
| wraparound | wraparound_000 | 38.6 | 8 | 990 | 1001 | 67 | 205448 | 252078 | 207367 | 25 | 39680 | 194 / 194 | 57.3 | 5: 1792²×2 dxt5; 19.2 |
| m60_rescue | 00_peak | 31.3 | 5 | 368 | 373 | 11 | 274508 | 204532 | 275726 | 1414 | 940305 | 149 / 149 | 44.8 | 8: 768²×2 dxt5; 12.6 |
| m60_rescue | 00_peak_a | 40.9 | 5 | 460 | 467 | 14 | 349517 | 257414 | 352249 | 1100 | 730757 | 141 / 141 | 55.3 | 8: 768²×2 dxt5; 9.6 |
| m60_rescue | 01_trail_a | 27.2 | 1 | 202 | 205 | 15 | 232665 | 178246 | 235101 | 818 | 546630 | 127 / 127 | 42.5 | 8: 768²×2 dxt5; 7.9 |
| m60_rescue | 02_trail | 72.3 | 1 | 1431 | 1468 | 24 | 562705 | 447115 | 568835 | 1372 | 862147 | 421 / 421 | 83.9 | 8: 768²×2 dxt5; 9.0 |
| m60_rescue | 03_trail | 46.1 | 3 | 567 | 570 | 37 | 365512 | 303513 | 369625 | 740 | 483515 | 293 / 293 | 56.2 | 8: 768²×2 dxt5; 8.8 |
| m60_rescue | 04_boulders | 57.8 | 1 | 805 | 827 | 27 | 420227 | 356344 | 436124 | 1306 | 848905 | 200 / 200 | 74.4 | 8: 1024²×2 dxt5; 13.0 |
| m60_rescue | 05_caves | 18.4 | 1 | 201 | 213 | 16 | 171231 | 114721 | 182017 | 476 | 684337 | 102 / 102 | 45.3 | 8: 1024²×2 dxt5; 10.9 |
| m60_rescue | 06_caves | 35.5 | 1 | 426 | 498 | 21 | 270243 | 230051 | 312711 | 685 | 1962252 | 83 / 83 | 58.8 | 5: 1024²×2 dxt5; 11.6 |
| m60_rescue | 13_rally_point | 10.7 | 1 | 206 | 258 | 19 | 55651 | 71102 | 66959 | 278 | 1418713 | 79 / 79 | 31.3 | 8: 768²×2 dxt5; 9.2 |
| m60_rescue | 14_rally_point | 9.4 | 3 | 52 | 54 | 21 | 59670 | 63800 | 63490 | 112 | 381055 | 73 / 73 | 25.1 | 8: 768²×2 dxt5; 6.9 |
| m60_rescue | 15_rally_point | 39.8 | 3 | 93 | 122 | 31 | 258202 | 294930 | 338135 | 200 | 586367 | 155 / 155 | 57.1 | 8: 768²×2 dxt5; 8.7 |
| m60_rescue | 16_rally_point | 12.2 | 2 | 133 | 178 | 23 | 83857 | 84262 | 93239 | 327 | 545430 | 153 / 153 | 32.9 | 8: 768²×2 dxt5; 7.4 |
| m60_rescue | 17_infinity_berth | 24.6 | 1 | 448 | 535 | 35 | 115145 | 172139 | 120965 | 330 | 505809 | 198 / 198 | 76.8 | 8: 768²×2 dxt5; 6.6 |
| m60_rescue | 18_infinity_causeway | 2.7 | 1 | 110 | 136 | 21 | 11965 | 16144 | 14939 | 586 | 323600 | 150 / 150 | 35.0 | 8: 768²×2 dxt5; 6.9 |
| m60_rescue | 19_infinity_causeway | 7.6 | 2 | 25 | 26 | 26 | 37655 | 51565 | 37663 | 485 | 268930 | 224 / 224 | 34.6 | 8: 768²×2 dxt5; 7.3 |
| m60_rescue | 20_infinity_causeway | 30.8 | 3 | 174 | 182 | 44 | 151909 | 218720 | 152735 | 817 | 769979 | 555 / 555 | 89.6 | 8: 768²×2 dxt5; 13.9 |
| m60_rescue | 21_facilities_elevator | 28.5 | 1 | 42 | 50 | 14 | 126963 | 201120 | 127107 | 629 | 515040 | 125 / 125 | 61.7 | 8: 1024²×2 dxt5; 13.4 |
| m60_rescue | 22_infinity_outer_deck | 45.0 | 1 | 713 | 1113 | 104 | 247238 | 329048 | 350997 | 676 | 249100 | 526 / 526 | 87.9 | 5: 1024²×2 dxt5; 10.6 |
| m60_rescue | 99_skybox_a | 5.2 | 1 | 6 | 6 | 8 | 35581 | 40852 | 35581 | 0 | 0 | 56 / 56 | 7.6 | 8: 512²×2 dxt5; 2.4 |
| m60_rescue | 01_trail_b | 29.2 | 5 | 241 | 242 | 11 | 268089 | 181541 | 269100 | 1009 | 567254 | 135 / 135 | 42.1 | 8: 768²×2 dxt5; 10.9 |
| m60_rescue | 01_trail_c | 38.9 | 1 | 370 | 374 | 11 | 318758 | 244802 | 322676 | 1096 | 708494 | 206 / 206 | 50.2 | 8: 768²×2 dxt5; 12.0 |
| m60_rescue | 17_air_lock | 22.1 | 1 | 858 | 938 | 71 | 122775 | 153657 | 124704 | 202 | 170581 | 215 / 215 | 55.5 | 8: 768²×2 dxt5; 6.1 |
| m60_rescue | 00_peak_vista | 21.7 | 1 | 10 | 12 | 10 | 134860 | 172450 | 161912 | 0 | 0 | 47 / 47 | 22.6 | 8: 256²×2 dxt5; 2.7 |
| m60_rescue | cin_m60_peak | 13.6 | 1 | 96 | 164 | 14 | 139927 | 88395 | 174348 | 286 | 235822 | 46 / 46 | 26.6 | 8: 1024²×2 dxt5; 14.2 |
| m60_rescue | cin_m62_bunker | 45.7 | 1 | 354 | 462 | 56 | 359745 | 333983 | 404675 | 198 | 127978 | 45 / 45 | 66.0 | 8: 1280²×2 dxt5; 19.4 |
| m60_rescue | cin_m65_atinfinity | 36.1 | 1 | 447 | 505 | 68 | 253694 | 279686 | 267835 | 193 | 152004 | 85 / 85 | 58.2 | 5: 1024²×2 dxt5; 6.7 |
| m60_rescue | 16_rallypoint_infinity_berth | 0.3 | 1 | 2 | 2 | 4 | 1550 | 1148 | 1550 | 40 | 36960 | 6 / 6 | 1.7 | 8: 256²×2 dxt5; 0.6 |
| ff84_temple | ff84_temple_bsp01 | 97.3 | 18 | 975 | 1062 | 69 | 519228 | 617305 | 562580 | 1072 | 687034 | 2018 / 2018 | 106.4 | 5: 1024²×2 dxt5; 9.2 |

Per level:

| | `wraparound` | `m60_rescue` | `ff84_temple` |
|---|---|---|---|
| scenario tag MB (child scenarios) | 0.9 (5) | 13.5 (11) | 2.8 (6) |
| BSPs | 1 | 27 | 1 |
| sbsp MB | 38.6 | 753.7 | 97.3 |
| clusters | 8 | 49 | 18 |
| IG definitions / instances | 990 / 1001 | 8840 / 9980 | 975 / 1062 |
| material slots (sum over BSPs) | 67 | 756 | 69 |
| triangles unique / drawn | 205448 / 207367 | 5429842 / 5860998 | 519228 / 562580 |
| vertices unique | 252078 | 5091280 | 617305 |
| parts drawn (clusters + per instance) | 1641 | 12629 | 2413 |
| prefab references / triangles they add | 25 / 39680 | 15375 / 14621964 | 1072 / 687034 |
| lightmap tags MB | 57.3 | 1323.7 | 106.4 |
| lightmap bitmap pixels MB | 19.2 | 249.3 | 9.2 |
| lights in lighting_info: definitions / instances | 194 / 194 | 4595 / 4595 | 2018 / 2018 |
| zone sets (most BSPs in one set) | 1 (1) | 29 (3) | 7 (1) |
| skies: block elements / unique tags | 1 / 1 | 9 / 9 | 1 / 1 |
| `scenery` (palette) | 230 (23) | 52 (13) | 240 (13) |
| `bipeds` (palette) | 0 (0) | 26 (6) | 0 (3) |
| `vehicles` (palette) | 0 (0) | 29 (21) | 20 (6) |
| `equipment` (palette) | 0 (8) | 38 (13) | 25 (8) |
| `weapons` (palette) | 0 (1) | 47 (48) | 7 (79) |
| `machines` (palette) | 25 (4) | 5 (4) | 65 (33) |
| `terminals` (palette) | 0 (0) | 2 (2) | 0 (0) |
| `controls` (palette) | 0 (0) | 22 (16) | 14 (6) |
| `sound scenery` (palette) | 28 (5) | 512 (29) | 114 (9) |
| `effect scenery` (palette) | 0 (1) | 0 (0) | 0 (0) |
| `crates` (palette) | 29 (9) | 289 (49) | 258 (34) |
| `creatures` (palette) | 0 (0) | 0 (3) | 0 (0) |
| `spawners` (palette) | 0 (0) | 9 (2) | 1 (0) |
| **all object placements** | **312** | **1031** | **744** |
| decorator placements | 0 | 68437 | 6890 |
| `decals` (`decal palette`) | 0 (0) | 0 (41) | 0 (0) |
| `airprobes` | 5 | 0 | 0 |
| `atmosphere` | 1 | 32 | 3 |
| `atmosphere dumplings` | 0 | 28 | 5 |
| `camera fx palette` | 0 | 27 | 0 |
| `flocks` | 0 | 4 | 0 |
| `squads` | 0 | 256 | 199 |
| `character palette` | 0 | 47 | 43 |
| `cinematics` | 0 | 4 | 0 |
| `puppetShows` | 0 | 22 | 6 |

Zero in all three: `giants`, `dispensers`, `cubemaps`, `weather palette`. The root tags hold almost nothing:
wraparound's own tag has 1 of 230 scenery and 2 of 29 crates; the rest is in `wraparound_spawns` (194 scenery),
`wraparound_ordnance` (35), `wraparound_ca_gamemodes`, `wraparound_gamemodes`, `wraparound_audio`. A full Lbsp
references 8 bitmaps: per-pixel `color` (2-layer DXT5 array), `direction` (3-layer DXN array), `analytic` (2D),
`overlay micro` (a8), `overlay macro` (r16g16, 1/8 size), `refinement dxt3a` (r8, 8060 wide), and two per-vertex
maps (`vMF per-vertex 565`, a 1024-wide 5-layer r5g6b5 array, and `... lite 565`); 139 of the kit's 275 Lbsps have
the three overlay/refinement maps, and 10 Forge Lbsps use `forge per-pixel color` / `forge per-pixel sun` instead
`[insp]`. Every wetness reference is missing (1, 27, 1). Haven has no cubemap bitmap; ff84_temple's
`bsp specific cubemap` is one 256² DXT1 cube. In `wraparound_000`, 677 of 998 meshes have parts; the other 321 are
empty. m60 keeps at most 3 of its 27 BSPs in a zone set; the heaviest zone set is 111 MB of sbsp and 3.1 M
triangles with prefabs, against 754 MB and 20.5 M for all 27 `[calc]`.

## 3. Across every scenario and every BSP

Scenario tables: block counts `[insp]` of the root of every `.scenario`; decorator placements `[find]`
(`decorators[0]/decorator count` in H3 on, sum of `decorators[0]/groups[]/decorator count` in H2; both checked equal
to the summed `placements` block counts on guardian and coagulation). "Level root" = a scenario no other scenario
lists as a child and whose BSP references resolve. Per-level triangle totals are all BSPs drawn at once.

**CE** - 59 scenario files; 39 are level roots (not a child scenario, at least one BSP resolves); child-scenario trees merged in the "level roots" columns.

| count | files n>0 | every file: min / median / max / total | roots n>0 | level roots: min / median / max / total | palette per root: min / median / max |
|---|---|---|---|---|---|
| `structure bsps` | 59 | 1 / 2 / 13 / 244 | 39 | 1 / 1 / 13 / 97 |  |
| `scenery` | 57 | 0 / 24 / 1501 / 8851 | 38 | 0 / 53 / 1529 / 8851 | 0 / 11 / 65 |
| `bipeds` | 21 | 0 / 0 / 72 / 542 | 11 | 0 / 0 / 107 / 542 | 0 / 0 / 20 |
| `vehicles` | 29 | 0 / 0 / 73 / 547 | 22 | 0 / 6 / 74 / 547 | 0 / 3 / 18 |
| `equipment` | 10 | 0 / 0 / 203 / 737 | 10 | 0 / 0 / 203 / 737 | 0 / 0 / 24 |
| `weapons` | 13 | 0 / 0 / 74 / 309 | 12 | 0 / 0 / 74 / 309 | 0 / 0 / 54 |
| `machines` | 23 | 0 / 0 / 352 / 1611 | 15 | 0 / 0 / 357 / 1611 | 0 / 0 / 23 |
| `controls` | 8 | 0 / 0 / 22 / 80 | 8 | 0 / 0 / 22 / 80 | 0 / 0 / 6 |
| `light fixtures` | 15 | 0 / 0 / 281 / 945 | 15 | 0 / 0 / 281 / 945 | 0 / 0 / 7 |
| `sound scenery` | 23 | 0 / 0 / 143 / 890 | 23 | 0 / 4 / 143 / 890 | 0 / 1 / 12 |
| **all object placements** | 58 | 0 / 43 / 2032 / 14512 | 38 | 0 / 79 / 2096 / 14512 |  |
| `decals` | 17 | 0 / 0 / 2061 / 3735 | 16 | 0 / 0 / 2061 / 3735 | 0 / 0 / 41 |
| `skies` | 48 | 0 / 1 / 5 / 67 | 37 | 0 / 1 / 11 / 67 |  |

Per level root, all BSPs together: sbsp MB min / median / max = 0.0 / 3.0 / 96.2; triangles drawn = 0 / 10494 / 364774 (largest: `levels/a10/a10.scenario`).

The 39 roots: 10 campaign missions and `levels/ui/ui`, 20 under `levels/test` (the multiplayer maps and `tutorial`),
8 under `digsite/`. The 20 children are the `_scavenger`, `_cinema`, `x10`-`x70` and `vic_d40` scenarios; each has a
BSP list of its own (usually the parent's) and its own placements. Detail objects exist in 4 of 96 BSPs only (`a30_a` 89,233 instances, `a30_b`
108,624, `c10_exteriora` 19,710, `c10_exteriorb` 25,703) `[insp]`.

**H2** - 68 scenario files; 68 are level roots (not a child scenario, at least one BSP resolves).

| count | files n>0 | min / median / max / total | palette: min / median / max |
|---|---|---|---|
| `structure bsps` | 68 | 1 / 1 / 8 / 118 |  |
| `scenery` | 63 | 0 / 19.5 / 829 / 6268 | 0 / 10.5 / 100 |
| `bipeds` | 19 | 0 / 0 / 94 / 568 | 0 / 0 / 21 |
| `vehicles` | 19 | 0 / 0 / 84 / 246 | 0 / 0 / 14 |
| `equipment` | 15 | 0 / 0 / 99 / 676 | 0 / 0 / 12 |
| `weapons` | 19 | 0 / 0 / 98 / 647 | 0 / 0 / 21 |
| `machines` | 35 | 0 / 1 / 206 / 1149 | 0 / 1 / 31 |
| `controls` | 14 | 0 / 0 / 57 / 93 | 0 / 0 / 3 |
| `light fixtures` | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 0 |
| `sound scenery` | 42 | 0 / 4 / 145 / 1290 | 0 / 2 / 21 |
| `light volumes` | 41 | 0 / 1.5 / 62 / 747 | 0 / 2.5 / 22 |
| `crates` | 49 | 0 / 20 / 384 / 3388 | 0 / 4 / 53 |
| `creatures` | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 1 |
| **all object placements** | 66 | 0 / 72 / 1292 / 15072 |  |
| decorator placements | 35 | 0 / 19.5 / 25353 / 124740 | 0 / 1 / 10 |
| `decals` | 28 | 0 / 0 / 474 / 1383 | 0 / 0 / 56 |
| `skies` | 65 | 0 / 1 / 16 / 185 |  |

Per level root, all BSPs together: sbsp MB min / median / max = 0.0 / 7.1 / 109.1; triangles drawn = 12 / 24155 / 413680 (largest: `scenarios/solo/07a_highcharity/07a_highcharity.scenario`).

All 68 are roots: 41 `scenarios/multi`, 15 `scenarios/solo`, 9 `digsite/`, 2 `scenarios/shared`, 1 `scenarios/ui`.
**Placements are inline.** 33 of 68 scenarios also reference `scenario_*_resource` tags (29 sets on disk, 567
references, 1 unresolved); those duplicate the inline blocks: of 29 compared pairs, scenery, light volumes and their
palettes are equal in 28, every other placement block and the decal blocks in 29 `[insp]`. The scenery mismatch
is `elongation` (resource 50, scenario 42).

**H3** - 49 scenario files; 48 are level roots (not a child scenario, at least one BSP resolves).

| count | files n>0 | min / median / max / total | palette: min / median / max |
|---|---|---|---|
| `structure bsps` | 48 | 0 / 1 / 16 / 147 |  |
| `scenery` | 46 | 0 / 143 / 1502 / 9378 | 0 / 23 / 75 |
| `bipeds` | 16 | 0 / 0 / 136 / 464 | 0 / 0 / 11 |
| `vehicles` | 29 | 0 / 1 / 22 / 251 | 0 / 4 / 15 |
| `equipment` | 41 | 0 / 19 / 85 / 1276 | 0 / 10 / 16 |
| `weapons` | 44 | 0 / 25 / 117 / 1308 | 0 / 17 / 22 |
| `machines` | 25 | 0 / 1 / 96 / 522 | 0 / 1 / 16 |
| `terminals` | 3 | 0 / 0 / 3 / 7 | 0 / 0 / 3 |
| `controls` | 15 | 0 / 0 / 24 / 84 | 0 / 0 / 5 |
| `sound scenery` | 34 | 0 / 19 / 220 / 2158 | 0 / 5 / 35 |
| `giants` | 3 | 0 / 0 / 2 / 4 | 0 / 0 / 1 |
| `effect scenery` | 36 | 0 / 4 / 86 / 769 | 0 / 2 / 36 |
| `light volumes` | 11 | 0 / 0 / 7 / 33 | 0 / 0 / 7 |
| `crates` | 43 | 0 / 83 / 1029 / 7840 | 0 / 32 / 115 |
| `creatures` | 0 | 0 / 0 / 0 / 0 | 0 / 1 / 6 |
| **all object placements** | 46 | 0 / 372 / 2061 / 24094 |  |
| decorator placements | 31 | 0 / 1047 / 108060 / 787464 |  |
| `decals` | 41 | 0 / 207 / 1493 / 13964 | 0 / 14 / 131 |
| `skies` | 45 | 0 / 1 / 5 / 66 |  |
| `cubemaps` | 40 | 0 / 29 / 192 / 2155 |  |
| `zone sets` | 47 | 0 / 1 / 34 / 238 |  |

Per level root, all BSPs together: sbsp MB min / median / max = 0.2 / 36.6 / 203.2; triangles drawn = 1063 / 349773 / 3444595 (largest: `levels/solo/010_jungle/010_jungle.scenario`).

Roots by folder: `levels/multi` 19 (8 of them the `s3d_*` maps), `levels/dlc` 13, `levels/solo` 11,
`levels/reference` 2, `levels/shared` 1, `levels/test` 1, `levels/ui` 1; `campaign_shared` has no BSP.
**Placements are inline and mirrored**: 44 of 49 scenarios reference split resource tags (951 references, 3
unresolved), and the copies have drifted: scenery counts are equal in 31 of 44 pairs, crates 33, decals 34, cubemaps
40, bipeds 43, decorators 42 of 42 `[insp]` (largest gap: `chill` 357 scenery inline, 269 in the resource).

**ODST** - 61 scenario files; 60 are level roots (not a child scenario, at least one BSP resolves).

| count | files n>0 | min / median / max / total | palette: min / median / max |
|---|---|---|---|
| `structure bsps` | 60 | 0 / 1 / 16 / 220 |  |
| `scenery` | 56 | 0 / 121 / 1618 / 12397 | 0 / 23 / 103 |
| `bipeds` | 21 | 0 / 0 / 136 / 796 | 0 / 0 / 11 |
| `vehicles` | 40 | 0 / 3 / 39 / 421 | 0 / 4 / 29 |
| `equipment` | 47 | 0 / 19 / 111 / 1560 | 0 / 9 / 16 |
| `weapons` | 51 | 0 / 24 / 117 / 1519 | 0 / 16 / 29 |
| `machines` | 35 | 0 / 1 / 600 / 2384 | 0 / 2 / 74 |
| `terminals` | 7 | 0 / 0 / 8 / 23 | 0 / 0 / 7 |
| `arg devices` | 3 | 0 / 0 / 31 / 61 | 0 / 0 / 7 |
| `controls` | 25 | 0 / 0 / 52 / 225 | 0 / 0 / 11 |
| `sound scenery` | 34 | 0 / 3 / 379 / 2472 | 0 / 3 / 35 |
| `giants` | 5 | 0 / 0 / 2 / 6 | 0 / 0 / 1 |
| `effect scenery` | 36 | 0 / 2 / 161 / 759 | 0 / 1 / 47 |
| `light volumes` | 7 | 0 / 0 / 20 / 47 | 0 / 0 / 14 |
| `crates` | 50 | 0 / 104 / 1337 / 12845 | 0 / 32 / 115 |
| `creatures` | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 6 |
| **all object placements** | 56 | 0 / 372 / 3934 / 35515 |  |
| decorator placements | 32 | 0 / 47 / 89562 / 746643 |  |
| `decals` | 40 | 0 / 182 / 6808 / 30858 | 0 / 13 / 202 |
| `skies` | 56 | 0 / 1 / 5 / 81 |  |
| `cubemaps` | 44 | 0 / 27 / 192 / 2440 |  |
| `zone sets` | 59 | 0 / 1 / 34 / 356 |  |

Per level root, all BSPs together: sbsp MB min / median / max = 0.2 / 36.3 / 498.7; triangles drawn = 1063 / 272731 / 3743644 (largest: `levels/atlas/l200/l200.scenario`).

Only 11 roots are ODST's missions (`levels/atlas`: c100, c200, h100, l200, l300, sc100-sc150). 43 are Halo 3
campaign and multiplayer levels (`levels/solo` 11, `levels/multi` 11, `levels/dlc` 21); the rest are reference 2,
shared 2 (one is `h100_for_shared`), test 1, ui 1.
Resource tags: 50 of 61 scenarios reference them; 46 of 1189 references do not resolve; scenery equal in 34 of 48
pairs, decals 37 of 56.

**Reach** - 50 scenario files; 47 are level roots (not a child scenario, at least one BSP resolves).

| count | files n>0 | min / median / max / total | palette: min / median / max |
|---|---|---|---|
| `structure bsps` | 48 | 0 / 2 / 16 / 181 |  |
| `scenery` | 42 | 0 / 210.5 / 475 / 9696 | 0 / 18.5 / 74 |
| `bipeds` | 17 | 0 / 0 / 39 / 160 | 0 / 0.5 / 15 |
| `vehicles` | 32 | 0 / 2.5 / 34 / 308 | 0 / 6 / 16 |
| `equipment` | 36 | 0 / 5 / 45 / 499 | 0 / 3 / 19 |
| `weapons` | 42 | 0 / 16.5 / 55 / 818 | 0 / 18 / 52 |
| `machines` | 29 | 0 / 2.5 / 164 / 760 | 0 / 3.5 / 21 |
| `terminals` | 10 | 0 / 0 / 9 / 26 | 0 / 0 / 9 |
| `controls` | 39 | 0 / 6 / 42 / 493 | 0 / 1 / 8 |
| `sound scenery` | 39 | 0 / 111 / 363 / 6694 | 0 / 14.5 / 33 |
| `giants` | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 0 |
| `effect scenery` | 39 | 0 / 18 / 139 / 1891 | 0 / 10 / 78 |
| `light volumes` | 4 | 0 / 0 / 1 / 4 | 0 / 0 / 3 |
| `crates` | 39 | 0 / 83.5 / 644 / 6107 | 0 / 25.5 / 135 |
| `creatures` | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 5 |
| **all object placements** | 45 | 0 / 503.5 / 1423 / 27456 |  |
| decorator placements | 38 | 0 / 16836 / 248264 / 2279572 |  |
| `decals` | 38 | 0 / 308.5 / 2096 / 30600 | 0 / 59.5 / 128 |
| `skies` | 45 | 0 / 1 / 8 / 76 |  |
| `cubemaps` | 43 | 0 / 53 / 166 / 3291 |  |
| `zone sets` | 47 | 0 / 1 / 36 / 244 |  |

Per level root, all BSPs together: sbsp MB min / median / max = 0.1 / 73.2 / 380.4; triangles drawn = 12 / 1153534 / 7658475 (largest: `levels/solo/m10/m10.scenario`).

Roots by folder: `levels/solo` 12, `levels/multi` 12, `levels/dlc` 10, `levels/firefight` 8, reference 2, test 2,
ui 1. Not roots: `campaign_shared_usage` (its one BSP reference does not resolve), `campaign_shared` and
`shared_shared` (no BSPs). Resource tags: 42 of 50 scenarios, all 1055 references resolve; scenery equal in 38 of
42 pairs, decals 38, bipeds 36. Firefight scenarios carry their mission's whole decorator block (`ff50_park` and
`m50` both 72,268).

**H4** - 454 scenario files; 51 are level roots (not a child scenario, at least one BSP resolves); child-scenario trees merged in the "level roots" columns.

| count | files n>0 | every file: min / median / max / total | roots n>0 | level roots: min / median / max / total | palette per root: min / median / max |
|---|---|---|---|---|---|
| `structure bsps` | 53 | 0 / 0 / 30 / 281 | 51 | 1 / 2 / 30 / 279 |  |
| `scenery` | 246 | 0 / 1 / 345 / 10988 | 49 | 0 / 240 / 479 / 10988 | 0 / 22 / 68 |
| `bipeds` | 42 | 0 / 0 / 12 / 130 | 17 | 0 / 0 / 26 / 130 | 0 / 0 / 13 |
| `vehicles` | 122 | 0 / 0 / 44 / 941 | 37 | 0 / 12 / 120 / 941 | 0 / 7 / 52 |
| `equipment` | 74 | 0 / 0 / 26 / 656 | 23 | 0 / 0 / 89 / 656 | 0 / 4 / 36 |
| `weapons` | 73 | 0 / 0 / 23 / 470 | 23 | 0 / 0 / 55 / 470 | 0 / 3 / 118 |
| `machines` | 150 | 0 / 0 / 66 / 1966 | 45 | 0 / 32 / 134 / 1966 | 0 / 9 / 103 |
| `terminals` | 2 | 0 / 0 / 2 / 4 | 2 | 0 / 0 / 2 / 4 | 0 / 0 / 4 |
| `controls` | 86 | 0 / 0 / 18 / 332 | 23 | 0 / 0 / 36 / 332 | 0 / 1 / 23 |
| `sound scenery` | 52 | 0 / 0 / 512 / 9901 | 48 | 0 / 153 / 512 / 9901 | 0 / 16 / 41 |
| `giants` | 0 | 0 / 0 / 0 / 0 | 0 | 0 / 0 / 0 / 0 | 0 / 0 / 1 |
| `effect scenery` | 12 | 0 / 0 / 25 / 98 | 8 | 0 / 0 / 40 / 98 | 0 / 0 / 16 |
| `crates` | 188 | 0 / 0 / 215 / 7733 | 45 | 0 / 66 / 594 / 7733 | 0 / 19 / 102 |
| `creatures` | 1 | 0 / 0 / 1 / 1 | 1 | 0 / 0 / 1 / 1 | 0 / 0 / 6 |
| `dispensers` | 6 | 0 / 0 / 13 / 60 | 6 | 0 / 0 / 13 / 60 | 0 / 0 / 6 |
| `spawners` | 3 | 0 / 0 / 8 / 10 | 2 | 0 / 0 / 9 / 10 | 0 / 0 / 2 |
| **all object placements** | 345 | 0 / 28 / 513 / 33290 | 49 | 0 / 613 / 1598 / 33290 |  |
| decorator placements | 38 | 0 / 0 / 210876 / 924241 | 36 | 0 / 5625 / 210876 / 950989 |  |
| `decals` | 8 | 0 / 0 / 124 / 383 | 8 | 0 / 0 / 124 / 383 | 0 / 0 / 41 |
| `skies` | 54 | 0 / 0 / 9 / 100 | 50 | 0 / 1 / 10 / 100 |  |
| `cubemaps` | 0 | 0 / 0 / 0 / 0 | 0 | 0 / 0 / 0 / 0 |  |
| `zone sets` | 52 | 0 / 0 / 30 / 343 | 51 | 1 / 2 / 30 / 342 |  |

Per level root, all BSPs together: sbsp MB min / median / max = 0.1 / 64.6 / 753.7; triangles drawn incl. prefab instances = 12 / 986528 / 20482962 (largest: `environments/solo/m60_rescue/m60_rescue.scenario`).

What the 454 files are `[deps]` on `child scenarios[]/tag`: **51 level roots** (`environments/solo` 10,
`levels/multi` 14, `levels/dlc` 16, `levels/firefight` 11), **400 child scenarios** (every reference resolves; trees
are up to 3 levels deep with up to 26 descendants; one child, `z11_valhalla_decorators`, has two parents, which is why the
root-side decorator total exceeds the per-file total), and 3 others (`campaign_shared`, `shared_shared` with no
BSP; `campaign_shared_usage` whose BSP is missing). Children are layers by discipline: names contain `audio` (48),
`narrative` (40), an `_e<n>_m<n>` Spartan Ops mission (34), `decorator` (30), `ordnance` (22), `design` (20), `spawn`
(20), `gamemode` (18), `fx`/`effect` (22), `art`, `decal`, `light`, `streaming`, and so on. The children hold 9,706
of the kit's 10,988 scenery, 6,782 of 7,733 crates, 1,740 of 1,966 machines, all 9,901 sound scenery, all 383
decals, and 915,080 of 924,241 decorator placements; zone sets and BSPs are only ever on the root (one exception:
`ff154_hillside_e9_m3` lists a BSP). The Spartan Ops mission children are alternatives, so the merged totals for
`levels/dlc/ff15x` overstate what any one mission shows. The kit has no `scenario resources` block; one stray set
of `scenario_*_resource` files exists and nothing references it.

### Every `.scenario_structure_bsp`

Cells are median / 90th percentile / max per BSP file unless the row says otherwise. Counts `[insp]`, geometry
`[find]`+`[calc]`.

| per BSP | CE | H2 | H3 | ODST | Reach | H4 level BSPs | H4 prefab BSPs |
|---|---|---|---|---|---|---|---|
| files | 96 | 105 | 143 | 219 | 157 | 278 | 2676 |
| total MB | 616.1 | 962.1 | 2940.2 | 4789.0 | 4393.5 | 6752.6 | 981.9 |
| file MB | 5.9 / 13.6 / 15.2 | 8.5 / 17.8 / 32.9 | 11.6 / 43.7 / 161.5 | 18.0 / 47.0 / 87.9 | 19.9 / 62.5 / 183.6 | 15.7 / 61.0 / 129.2 | 0.2 / 0.8 / 7.1 |
| clusters | 31 / 74 / 133 | 30 / 100 / 274 | 12 / 41 / 70 | 14 / 69 / 144 | 4 / 20 / 96 | 1 / 15 / 50 | 0 / 0 / 0 |
| IG definitions | - | 22 / 78 / 121 | 55 / 234 / 523 | 71 / 271 / 495 | 135 / 599 / 1016 | 153 / 758 / 1741 | 1 / 3 / 289 |
| IG instances | - | 66 / 316 / 595 | 327 / 1130 / 1909 | 368 / 1254 / 2103 | 839 / 4337 / 8080 | 195 / 960 / 2233 | 1 / 3 / 291 |
| material slots | 19 / 35 / 44 (collision materials) | 125 / 320 / 589 | 54 / 148 / 376 | 68 / 148 / 215 | 89 / 255 / 470 | 21 / 67 / 154 | 2 / 7 / 20 |
| meshes | 24 / 51 / 87 (lightmap groups) | clusters + IG defs | 63 / 264 / 584 | 95 / 337 / 587 | 137 / 613 / 1019 | 156 / 765 / 1758 | 1 / 3 / 289 |
| parts, unique | 149 / 372 / 566 | not read | 257 / 873 / 2116 | 295 / 1432 / 2954 | 325 / 1448 / 3415 | 235 / 1079 / 2465 | 2 / 7 / 465 |
| parts, drawn | 149 / 372 / 566 | not read | 968 / 2578 / 4834 | 1094 / 3436 / 6405 | 1921 / 6634 / 12687 | 334 / 1448 / 3499 | 2 / 7 / 469 |
| triangles, unique | 19484 / 46799 / 57532 | 21778 / 50458 / 95105 | 50404 / 200381 / 832810 | 63415 / 172677 / 291369 | 79772 / 261597 / 740494 | 87460 / 363862 / 791216 | 813 / 4218 / 47392 |
| vertices, unique | 31408 / 82796 / 96903 | 31279 / 68224 / 152229 | 51687 / 226113 / 1107311 | 73065 / 225888 / 420141 | 93486 / 327696 / 978987 | 102803 / 408861 / 918738 | 900 / 5512 / 52738 |
| triangles, drawn | 19484 / 46799 / 57532 | 27748 / 79688 / 133265 | 170525 / 619883 / 1403324 | 172147 / 451347 / 925644 | 372899 / 1244412 / 3451462 | 110148 / 461755 / 881768 | 813 / 4230 / 47392 |
| kit total triangles, unique | 2173000 | 2540274 | 13588382 | 17343842 | 18457418 | 40678284 | 4693382 |
| prefab references | - | - | - | - | - | 76 / 681 / 2813 | - |
| triangles drawn + prefabs | - | - | - | - | - | 293537 / 1018546 / 2370931 | - |

Share of drawn triangles that are instanced geometry rather than cluster meshes, kit-wide `[calc]`: H2 48%, H3 93%,
ODST 87%, Reach 96%, H4 100% (246 of the 278 H4 level BSPs have no cluster triangles at all; 79% of H4 mesh
slots have parts, against 95-97% in H3, ODST, Reach). H2 parts were not counted (the `parts` blocks are inside
`cluster data`; the section totals were enough for the triangle counts).

BSP render-material groups, kit-wide `[find]` on `materials[]/render method` (CE `lightmaps[]/materials[]/shader`,
H2 `materials[]/shader`): slots / unique tags / BSPs that use the group.

| kit | unique material tags (missing from kit) | groups |
|---|---|---|
| CE | 562 (0) | shader_environment 11538 / 315 / 94; shader_transparent_generic 3040 / 160 / 78; shader_transparent_chicago 904 / 62 / 18; shader_transparent_glass 883 / 13 / 44; shader_transparent_water 26 / 9 / 9; shader_transparent_chicago_extended 15 / 3 / 3 |
| H2 | 1423 (0) | shader 15674 / 1423 / 105 (water is `water definitions`: 37 of 105 BSPs) |
| H3 | 3460 (9) | shader 9374 / 2968 / 143; shader_terrain 398 / 209 / 79; shader_halogram 318 / 226 / 57; shader_foliage 68 / 18 / 29; shader_water 36 / 28 / 26; shader_custom 10 / 7 / 7; shader_decal 5 / 4 / 4 |
| ODST | 3347 (14) | shader 15555 / 2991 / 218; shader_terrain 498 / 181 / 124; shader_halogram 298 / 71 / 105; shader_black 211 / 2 / 55; shader_custom 205 / 40 / 64; shader_foliage 92 / 21 / 45; shader_water 48 / 39 / 36; shader_decal 5 / 2 / 4 |
| Reach | 3995 (45) | shader 15210 / 3276 / 157; shader_terrain 1212 / 380 / 99; shader_custom 410 / 78 / 51; shader_halogram 402 / 130 / 86; shader_water 141 / 68 / 53; shader_foliage 129 / 26 / 66; shader_glass 98 / 34 / 29; shader_decal 3 / 2 / 2; shader_mux 2 / 1 / 1 |
| H4 | 3833 (0) | material 16013 / 3833 / 2951 (the group does not say which are water) |

Zone sets, H3 on `[find]` on `zone sets[]/bsp zone flags`: in H3 and Reach kit scenarios the heaviest zone set is
usually the whole level (median share of sbsp bytes 1.00; 030_outskirts and m50 have a set with every BSP). ODST's
own missions and H4 do not: h100 and l200 at most 3 BSPs; H4 m020 4 of 23, m60 3 of 27, m30 9 of 30, m90 6 of 26.

## 4. References that do not resolve

Method `[deps]`+`[fs]`: breadth-first from the scenario. Depth 0 = the scenario plus, for CE and H4, every scenario
in its child tree; depth N = tags referenced by depth N-1. Every reference found in tags at depth 0-2 is resolved;
`.bitmap` tags are not opened. Counts are unique tags.

| level | seed scenarios | unique tags referenced within depth 3 (d1 / d2 / d3) | do not resolve | missing by depth (d1 / d2 / d3) | missing by group |
|---|---|---|---|---|---|
| CE `beavercreek` | 1 | 280 (28 / 57 / 195) | 0 (0.0%) | 0 / 0 / 0 | none; 14 `.model` references resolved to the `.gbxmodel` at the same path |
| CE `a10` | 5 | 2291 (402 / 521 / 1368) | 0 (0.0%) | 0 / 0 / 0 | none; 56 `.model` -> `.gbxmodel` |
| CE `c10` | 3 | 2499 (283 / 560 / 1656) | 0 (0.0%) | 0 / 0 / 0 | none; 58 `.model` -> `.gbxmodel` |
| H2 `lockout` | 1 | 412 (60 / 71 / 281) | 2 (0.5%) | 0 / 1 / 1 | wind 1, damage_effect 1 |
| H2 `07a_highcharity` | 1 | 3577 (375 / 1079 / 2123) | 16 (0.4%) | 5 / 4 / 7 | scenery 5, biped 2, weapon 2, character 1, projectile 1, particle 1, damage_effect 1, physics_model 1, sound_looping 1, bitmap 1 |
| H2 `coagulation` | 1 | 498 (57 / 85 / 356) | 1 (0.2%) | 0 / 0 / 1 | damage_effect 1 |
| H3 `guardian` | 1 | 2891 (184 / 641 / 2066) | 52 (1.8%) | 1 / 3 / 48 | render_method_template 25, bitmap 19, effect 2, sound 2, crate 1, weapon 1, scenario_lightmap_bsp_data 1, damage_response_definition 1 |
| H3 `040_voi` | 1 | 10215 (537 / 1748 / 7930) | 294 (2.9%) | 3 / 67 / 224 | sound 157, render_method_template 58, bitmap 31, scenario_lightmap_bsp_data 9, scenery 6, unknown group tag 6, effect 3, light 3, scenario 3, weapon 3, crate 2, sound_looping 2 (+9 more groups) |
| H3 `riverworld` | 1 | 3283 (201 / 731 / 2351) | 54 (1.6%) | 1 / 3 / 50 | bitmap 24, render_method_template 19, effect 3, weapon 3, sound 2, multilingual_unicode_string_list 1, scenario_lightmap_bsp_data 1, damage_response_definition 1 |
| ODST `guardian` | 1 | 2672 (176 / 569 / 1927) | 27 (1.0%) | 1 / 4 / 22 | bitmap 19, chud_definition 2, effect 2, crate 1, scenario_lightmap_bsp_data 1, damage_response_definition 1, particle 1 |
| ODST `h100` | 1 | 6860 (792 / 1581 / 4487) | 136 (2.0%) | 1 / 32 / 103 | bitmap 53, sound 39, scenario 10, scenario_lightmap_bsp_data 8, render_model 4, effect 4, render_method_template 4, scenery 2, light 2, vehicle 2, weapon 2, shader 1 (+5 more groups) |
| ODST `l200` | 1 | 5985 (504 / 1326 / 4155) | 127 (2.1%) | 3 / 18 / 106 | sound 51, bitmap 46, dialogue 6, scenario_lightmap_bsp_data 5, render_method_template 3, light 3, effect 2, particle 2, weapon 2, scenery 1, effect_scenery 1, character 1 (+4 more groups) |
| Reach `52_ivory_tower` | 1 | 3758 (235 / 863 / 2660) | 74 (2.0%) | 3 / 8 / 63 | bitmap 39, effect 8, equipment 4, sound 4, render_method_template 4, scenario 3, scenario_wetness_bsp_data 2, particle 2, structure_seams 1, weapon 1, material_effects 1, collision_model 1 (+4 more groups) |
| Reach `m50` | 1 | 8789 (540 / 1775 / 6474) | 129 (1.5%) | 3 / 32 / 94 | bitmap 61, scenario_wetness_bsp_data 13, sound 9, effect 8, render_method_template 7, equipment 3, scenario_structure_bsp 3, imposter_model 3, scenario 3, vehicle 2, particle 2, weapon 2 (+12 more groups) |
| Reach `forge_halo` | 1 | 5566 (447 / 1303 / 3816) | 70 (1.3%) | 2 / 12 / 56 | bitmap 24, effect 14, sound 4, equipment 3, light 3, particle 3, scenario 3, scenario_wetness_bsp_data 2, imposter_model 2, structure_seams 1, device_machine 1, weapon 1 (+9 more groups) |
| H4 `wraparound` | 6 | 5578 (200 / 1148 / 4230) | 230 (4.1%) | 3 / 128 / 99 | imposter_model 60, crate 29, equipment 25, device_machine 19, vehicle 18, scenery 10, device_control 10, bitmap 9, weapon 8, model_animation_graph 7, effect 7, sound 6 (+15 more groups) |
| H4 `m60_rescue` | 12 | 9811 (581 / 2649 / 6581) | 362 (3.7%) | 53 / 66 / 243 | sound 129, bitmap 51, imposter_model 29, scenario_wetness_bsp_data 27, weapon 27, hsc 16, vehicle 14, effect 12, render_method_template 11, style 7, multilingual_unicode_string_list 7, scenario_structure_lighting_info 5 (+20 more groups) |
| H4 `ff84_temple` | 7 | 6521 (226 / 1050 / 5245) | 199 (3.1%) | 2 / 7 / 190 | sound 96, weapon 28, bitmap 17, vehicle 14, multilingual_unicode_string_list 7, style 7, scenario_structure_lighting_info 5, effect 4, imposter_model 4, soundbank 3, particle 2, unknown group tag 2 (+10 more groups) |

What is missing, read from the lists (`out/missing_<game>_<level>.json`):

- **Bitmaps** are real shader parameters, not placeholders. guardian: 8 from `shader_terrain` tags (one points at `levels\temp\mp_temp_shaders\...`), 7 from `shader`, 4 from `shader_halogram`. m50: 37 from `shader`, 8 `shader_terrain`, 4 `decal_system`, 3 `shader_water`, and the `m50_060` cubemap bitmap. H4 m60: 27 from `material`, 13 `decal_system`, 7 `vision_mode`.
- **`render_method_template`** (H3 19-58 per level, fewer in ODST, Reach, H4): some of the generated templates under `shaders\shader_templates\` and `shaders\decal_templates\` named by `render_method/postprocess[0]/shader template` are absent. The kits do ship templates `[list]`: H3 1,340, ODST 1,364, Reach 1,192, H4 136.
- **`scenario_lightmap_bsp_data`** in H3 and ODST: the `_per_vertex_all` tags. **`scenario_wetness_bsp_data`**: every one these Reach and H4 levels reference (the Reach kit has 53 wetness tags for other BSPs; the H4 kit has none). **`imposter_model`** in Reach and H4: referenced from `.model` tags (`imposter model`), among them the four m60 sky models; the kits ship about 1,670 others.
- **`scenery`** in H3 040_voi: 5 of the 6 come from the BSPs' own `environment object palette[]/definition`.
- **`scenario`**: back-references from `.model` and `.cinematic` tags (`scenario load parameters[]/scenario`, `scenario and zone set/scenario`) in 040_voi, h100 and m50; not level content.
- **Sounds** dominate the campaign levels (157 in 040_voi, 129 in m60) and do not matter to a preview.
- **CE**: object tags reference `model` with either group. Kit-wide `[find]` on the `model` field: 618 references, 399 with the `.model` group, and all 399 have a `.gbxmodel` at the same path and no `.model`.

## 5. Budgets for one large level per game

Method: sizes `[fs]`; BSP shaders = unique references under the BSPs' `materials[]`, `collision materials[]`
(CE also `lightmaps[]/materials[]`) `[deps]`, plus the same on every prefab BSP reached in H4; bitmaps = the
`.bitmap` references of those shader tags (direct only; bitmaps reached through templates, shared `.shader_*`
parents or functions are not followed); placed objects = each placement's `type` index `[find]` mapped to its
palette entry `[deps]`, over the level's scenario files; render models = object -> `model` -> `.render_model`
(CE: `.gbxmodel`, with the fallback above), skies included from H3 on; object shaders and bitmaps as for the BSP.
Rough in these ways: collision-only materials count as BSP shaders; `deps --unique` hides a palette slot that
repeats an earlier reference (0-3 placements per level could not be mapped); AI squads, effects, weapons held by
bipeds, vehicle seats and attachments are not followed, so the object side is a floor; bitmap MB is tag size on
disk, which is the stored pixel data plus a small header, not GPU memory after any format conversion.

| | CE `a10` | H2 `07a_highcharity` | H3 `040_voi` | ODST `h100` | Reach `m50` | H4 `m60_rescue` |
|---|---|---|---|---|---|---|
| BSPs | 9 | 8 | 9 | 11 | 13 | 27 |
| sbsp tags, MB | 96.2 | 109.1 | 174.2 | 498.7 | 380.4 | 753.7 |
| prefab BSPs reached: unique tags / MB | - | - | - | - | - | 382 / 122.9 |
| lightmap tags: count / MB | 0 / 0.0 | 8 / 133.7 | 10 / 258.4 | 15 / 481.9 | 14 / 470.1 | 28 / 1323.7 |
| lightmap bitmap tags: count / MB | 9 / 14.9 | 8 / 236.3 | 18 / 80.2 | 22 / 90.8 | 24 / 50.5 | 207 / 251.8 |
| **sbsp + lightmap tags + lightmap bitmaps, MB** | **111.1** | **479.1** | **512.8** | **1071.4** | **901.0** | **2452.2** |
| unique shader/material tags on the BSPs | 48 | 113 | 196 | 223 | 377 | 443 |
| &nbsp;&nbsp;by group | shader_environment 45, shader_transparent_generic 3 | shader 113 | shader 188, shader_terrain 7, shader_foliage 1 | shader 199, shader_custom 8, shader_halogram 7, shader_terrain 4, shader_foliage 2, shader_black 2, shader_water 1 | shader 317, shader_custom 21, shader_terrain 15, shader_halogram 12, shader_foliage 5, shader_glass 4, shader_water 3 | material 443 |
| unique bitmaps those shaders reference: count (missing) / MB | 70 (0) / 25.2 | 151 (0) / 25.9 | 463 (26) / 165.7 | 456 (44) / 164.2 | 601 (55) / 185.4 | 614 (33) / 534.5 |
| object placements | 788 | 1196 | 1719 | 3934 | 1106 | 1031 |
| unique object tags in palettes | 89 | 139 | 237 | 348 | 190 | 151 |
| unique object tags actually placed (not in kit) | 85 (0) | 113 (2) | 164 (1) | 329 (0) | 152 (1) | 115 (0) |
| unique render models behind placed objects + skies: count / MB | 60 / 10.1 | 88 / 51.9 | 148 / 84.0 | 262 / 121.8 | 109 / 110.4 | 84 / 142.2 |
| unique shaders on those render models | 173 | 269 | 394 | 582 | 384 | 376 |
| unique bitmaps those reference: count (missing) / MB | 201 (0) / 71.4 | 442 (1) / 162.4 | 737 (64) / 294.5 | 940 (92) / 260.3 | 652 (76) / 172.6 | 547 (42) / 419.9 |
| **all unique shaders / bitmaps (BSP + objects)** | **204 / 237** | **358 / 542** | **571 / 1122** | **760 / 1243** | **719 / 1114** | **785 / 1080** |
| **all unique bitmap tags, MB on disk** | **84.9** | **182.1** | **442.1** | **369.7** | **314.1** | **915.4** |

Reading the table for a budget:

- Tag bytes to parse for structure + lighting alone run from 0.1 GB (CE) through 0.5 GB (H2, H3) and about 1 GB (ODST, Reach) to 2.5 GB (H4 m60). At the measured 200-350 MB/s that is under a second for CE, 1.5-5 s for H2 through Reach and about 10 s for m60, single-threaded, before any geometry is built.
- Lightmap tags are as large as or larger than the BSPs from H2 on (H4: 1.3 GB against 0.75 GB), yet the lightmap *pixels* are small: 10 MB per full-size H3 BSP, 0.2-12 MB per Reach BSP, 0.6-19 MB per H4 BSP. The bulk of an Lbsp is per-instance and per-vertex data and its own copy of geometry (`imported geometry`).
- H2 is the outlier for lightmap pixels: the kit's lightmap pages are uncompressed a8r8g8b8 (07a: 236 MB; coagulation alone 82 MB).
- Draw counts with everything visible: CE a10 1,866 batches; H3 040_voi 15,408 parts; ODST h100 35,836; Reach m50 46,532; H4 m60 12,629 plus 15,375 prefab instances. Unique meshes are far fewer (Reach m50: 3,497 definitions for 29,482 instances), so instancing by definition is the lever.
- Decorators are the largest per-instance count from H3 on: 61 k (040_voi), 72 k (m50), up to 248 k in one Reach scenario (m10) and 211 k in one H4 child scenario (`m020_decorators`); H2 peaks at 25 k (05a_deltaapproach).

## 6. Surprises that change how a level loader must work

1. **Halo 4 levels are trees of scenarios.** 400 of 454 `.scenario` files are children; a root holds the BSPs, zone sets and lightmap reference and few placements (12% of the kit's scenery, 1% of its decorator placements). A loader that reads only the opened tag shows a nearly empty level. Spartan Ops children are alternative missions over one set of BSPs.
2. **Halo 4 BSPs are mostly prefabs.** 2,676 of 2,954 sbsp files are prefab BSPs (`.prefab` -> `bsp reference`), and 217 of the 278 level BSPs carry 71,734 `external references` between them. In m60 the prefab instances add 14.6 M drawn triangles to the BSPs' own 5.9 M. 21 of the 2,697 prefab tags referenced are not in the kit. A level BSP's own geometry is all instanced: clusters carry no triangles in 246 of 278.
3. **Kit BSPs hold import-time data, not render-ready data** (H3 on, all 3,473 sbsp files `[insp]`): `render geometry/api resource`, `decorator instance buffer/api resource` and `resource interface/tag_resources` are null; vertices and indices are in `per mesh temporary[]/raw vertices` and `raw indices`. The sbsp's `decorator sets`, `decorator instance buffer/meshes`, `runtime decals` and (Reach, H4) `preplaced decals` are empty in every kit BSP, so decorator and decal geometry has to be built from the scenario's placements.
4. **Placements exist twice in H2, H3, ODST and Reach**: inline in the scenario and in `scenario_*_resource` tags, and the two disagree (scenery counts differ in 13 of 44 H3 scenarios; section 3). Which one the tools treat as the truth was not read here; it needs an engine answer before a loader picks.
5. **Halo CE**: 399 of 618 object `model` references name the `.model` group and only resolve as `.gbxmodel`. Campaign scenarios have child scenarios that repeat the BSP list. 7 of 96 BSPs have no `lightmap bitmaps` reference (`b40_b1`, `b40_b2`, `b40_c2`, `c40_a1`, `c40_a2`, `d40_space`, `ui`), and every BSP has at least one lightmap group whose `bitmap` is -1.
6. **The ODST kit is mostly Halo 3 content with older layouts.** 43 of its 60 level roots (`levels/solo`, `levels/multi`, `levels/dlc`) are Halo 3 levels. 17 of its scenario_lightmap tags keep the per-BSP data inline in a `lightmap BSP's` block (up to 90 MB in the scenario_lightmap itself; `110_hc` and `005_intro` have no external Lbsp at all, and `110_hc`'s 16 inline bitmap references are all missing); the H3 kit has the inline form only in 3 reference/test scenarios. Its copy of `120_halo` has a lightmap tag that resolves no Lbsp for any of 11 BSPs. The union of root block names in H3/ODST/Reach scenario files includes `light fixtures`, `netgame equipment`, `@child scenarios` and (Reach) `mv * palette`, so tags of several layout versions coexist; each must be read through its own layout.
7. **Per-vertex lightmap data is mostly absent.** H3: all 129 `per-vertex lightmap BSPs` references are missing. ODST: 129 of 161 missing; 28 of the 32 present are under `levels/atlas`. Reach has no per-vertex list; 9 Lbsp references are missing and 9 scenarios have fewer Lbsps than BSPs (one BSP in each of 7 multiplayer maps, 2 of m45's 16, 1 of m70_bonus's 2); 24 Lbsps reference no bitmap. H4: 1 Lbsp missing, 9 with no bitmap, 13 bitmap references missing.
8. **Levels with no lightmap at all** (scenario has BSPs, no usable lightmap reference): H2 `shared`, `single_player_shared` (2 of 118 BSP references lack `structure lightmap`); H3 `mainmenu`, `campaign_shared_usage`; ODST `anxiety`, `battlecreek`, `landslide`, `sanctuary`, `sandbox`, `h100_for_shared`, `campaign_shared_usage`, `box` (reference set, file missing); Reach `m70_a`, `mainmenu` (missing file), `campaign_shared_usage`; H4 `m05_prologue`, `m95_epilogue` (missing file), `ff154_hillside_e9_m3`, `campaign_shared_usage`.
9. **BSPs with no or placeholder geometry**: CE 2 with zero triangles (`d40_space`, `ui`). H2 5 with 12 triangles (`shared`, `01outro_bsp`, `cableroom`, `cableroom2`, `bsp_x05`). H3 7 with 12 (in seven campaign missions, e.g. `040_bsp_080`). ODST 1 with zero (`c200`), 8 with 12. Reach 2 with zero (`m45_040`, `mainmenu_lobbies`), 9 with 12 (among them four `_hidden` BSPs and four of m45's). H4 17 with zero (among them 3 prefab BSPs and sky BSPs such as `m020/00_skybox`), 14 with 12. Scenarios whose BSP reference does not resolve: `campaign_shared_usage` in Reach and H4, one each.
10. **Cubemaps**: the H4 `cubemaps` block is empty in all 454 scenarios; only 95 of 281 BSP references set `bsp specific cubemap`. In H3, ODST, Reach the per-BSP cubemap bitmap is missing for 3 of 114, 12 of 172 and 26 of 170 references.
11. **Scenario decals nearly vanish in H4**: 383 in the whole kit (8 scenarios), against 13,964 in H3 and 30,600 in Reach.
12. **Placement blocks that are always empty**: `light fixtures` and `creatures` in H2; `creatures` in H3, ODST, Reach (the `creature palette` is not empty: 25 H3 scenarios fill it, and `flocks[]/boid creature` indexes it `[def]`); `giants` in Reach and H4. H4 also never uses `scenario attached effects`, `scenario attached lens flares`, `scenario attached light cones`, `scriptable light rigs`, `neuticles`, `weather palette`, `weather dumplings`, `cinematic lighting palette`. H3, ODST and Reach never use `screen effect references`; no kit after CE uses `detail object collection palette`. Counted over every scenario file of each kit `[insp]`.
13. **BSPs carry their own object palette** in H2 (55 of 105 BSPs, 1,378 `environment objects`), H3 (45 of 143, 2,021), ODST (57, 2,206) and Reach (20, 368): `environment object palette[]/definition` plus `environment objects[]`. Whether the game spawns them was not read; in 040_voi five of those palette entries do not resolve.
14. **"scenery" is not all visible scenery.** Multiplayer scenarios place spawn and game-mode markers as scenery (H4 `wraparound_spawns`: 194 scenery; `z11_valhalla_spawns`: 345, the kit maximum), and sound scenery outnumbers scenery in H4 campaign (m60: 512 against 52). Object-count budgets from these tables are upper bounds on drawn objects.
15. **Zone sets cannot be assumed small.** Most H3 and Reach kit scenarios have a zone set that holds all, or all but one, of the BSPs (030_outskirts 6 of 6, m50 13 of 13, 040_voi 8 of 9); ODST's missions and H4 do not. A preview that draws "the level" in H4 m60 draws 27 BSPs of which no zone set holds more than 3 (20.5 M triangles against 3.1 M in its heaviest zone set).
16. **Halo 3 `s3d_*` maps** (8 multiplayer maps in the kit) are single-BSP files of 72-162 MB with Lbsps up to 225 MB; the largest campaign BSP is 62 MB and the largest campaign Lbsp 74 MB (`030_bsp_040`). They set the per-tag worst case for H3.

Not readable with the shell at this cost, so not reported: which H4 materials are water; H2 part counts; anything
about what the engine draws or skips.
