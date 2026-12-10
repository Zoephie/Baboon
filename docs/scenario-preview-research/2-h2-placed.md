# Halo 2 (MCC) — what stands in a level, and how the game creates, lights and draws it

Round 2 research for the scenario previewer. Builds on `1-h2-level.md` (frame order, structure, lightmap tag, sky, fog, water, bloom); nothing there is repeated.

## 0. Sources, method, marks

| Mark | Meaning |
|---|---|
| `[read]` | Decompiled. `M` = `halo2_mcc/halo2_tag_test.exe.i64` (MCC game, the target). `S` = `halo2_mcc/sapien.exe.i64` (MCC Sapien, second MCC witness). `X` = `halo2_xbox/2003/tools/bin/halo2tagdebug.xbe.i64` (2003, symbols; used to name things only). |
| `[tag]` | Seen in a kit tag under `~/Halo/halo2_mcc/tags`, or in `definitions/halo2_mcc/<group>.json`. |
| `[inferred]` | Follows from the above; the deciding code was not read. |

- **MCC wins.** 2003 has 11 object types, a different placement datum and creates everything but scenery and light fixtures in one loop (`X object_placement_create_objects 0x1684C0`); MCC has 13 types and a BSP policy per placement. Do not port 2003.
- The 2003 `sapien.exe.i64` was **not opened**: the MCC Sapien was offered mid-round and used instead.
- Offsets are **in-memory** offsets. They equal the definition layout with `useless_pad` fields removed (e.g. scenery placement is 96 bytes, not 112).
- Helpers: `tag_get` `M 0x460660`, `tag_block_get_element` `M 0x45EA30`, `global_scenario_get` `M 0x410690`, `global_structure_bsp_get`, `game_in_editor` `M 0x407A00`.
- 80 functions were named in `M` this round and the database saved (index in the appendix). Addresses are authoritative.
- Kit levels checked: campaign `scenarios\solo\05a_deltaapproach` (3 BSPs), multiplayer `scenarios\multi\ascension` (1 BSP).

---

## 1. Placement → object creation

### 1.1 Loading a scenario from loose tags: resources are authoritative `[read]`

| Step | Function | Rule |
|---|---|---|
| 1 | `scenario_load` `M 0x4121F0` (scenario.cpp) | Loads `globals\globals`; peeks the scenario with `tag_load('scnr', name, 0x44)` (0x40 = no group postprocess) to read `type`; unloads; then the real load `tag_load('scnr', name, 0)`. |
| 2 | `tag_load_internal` `M 0x461F70` → `tag_group_postprocess` `M 0x45C810` | Calls the group's postprocess proc with `(tag_index, flags & 1)`. The scenario group record is at `M 0xE68930`, proc `M 0x542470`. |
| 3 | `scenario_postprocess(index, for_editing)` `M 0x542470`; `S 0x56F9B0` is the same code | When `for_editing == 0` (both game and editor branches): **merge resources** (`M 0x4BD0C0 → scenario_resources_merge 0x4BD0E0`), merge scripts (`0x4BCF30`), merge AI resources (`0x4BCCC0`), then structure objects (§1.8), object-name postprocess, BSP reference checks. |
| 4 | `scenario_resources_merge(scenario, 1)` `M 0x4BD0E0`; `S 0x5EC200` | Runs only if `scenario resources` (+840) has an element with `references` count > 0. For each of 16 resource types (table `M 0xE471D0`): if the reference is not NONE, every scenario field that resource owns is **cleared** (a non-empty block first logs `'%s' referenced by resource '%s' that is about to be stomped over isn't empty!`); the resource tag is loaded, its fields copied into the scenario (`M 0x4BD9C0`), the resource unloaded. A NONE reference logs `missing scenario resource` and leaves the inline block alone. |

**Answer to the census question.** In the MCC game *and* in MCC Sapien, a scenario loaded from loose tags takes its placements from the `scenario_*_resource` tags whenever `scenario resources[0].references[type]` is set; the inline copy of those blocks is discarded in memory. Inline data is only used for a type whose reference is NONE. Sapien's save path (`S 0x4943C7` → split `S 0x5ED850`, "Saving resource '%s' succeeded") writes the in-memory blocks out to the resource tags: fields of kind 1 are lent to the resource by a shallow block copy and released afterwards (`S 0x5EE3D0`), kind 2 are deep-copied; neither removes them from the scenario in memory, which is how an inline copy can also reach disk `[read S, tail of save not read]`. What `tool` does was not read (its database was not in this round's set).

`[tag]` 05a: scenario `scenery` 326 / resource `scenerys` 326, `decals` 10 / 10, element 0 identical in both. `scenario resources[0]`: 16 references, 5 script sources, 2 AI resources.

A previewer should do what the game does: for each resource type with a reference, read the resource tag; fall back to the inline block only when the reference is NONE.

### 1.2 Object types and their placement blocks `[read: table M 0xEAB48C, 13 entries; max counts M 0xD5EE5C]` `[tag: scenario.json]`

Type definition record: name +0, group +4, datum size +8, placement block offset +10, palette block offset +12, placement element size +14, function table from +16 (slot 7 `new`, slot 8 `place`), parent types from +144.

| # | Type | Group | Placements (scenario offset, element bytes, max) | Palette offset | `place` |
|---|---|---|---|---|---|
| 0 | biped | `bipd` | `bipeds` +152, 84, 128 | +164 | unit `0x88AE70` |
| 1 | vehicle | `vehi` | `vehicles` +176, 84, 256 | +188 | `0x8D3E50` |
| 2 | weapon | `weap` | `weapons` +224, 84, 128 | +236 | `0x8A35F0` |
| 3 | equipment | `eqip` | `equipment` +200, 56, 256 | +212 | `0x8A8110` |
| 4 | garbage | `garb` | none | | |
| 5 | projectile | `proj` | none | | |
| 6 | scenery | `scen` | `scenery` +128, 96, 2000 | +140 | `0x901670` |
| 7 | machine | `mach` | `machines` +260, 76, 400 | +272 | device `0x8A9160`, machine `0x904ED0` |
| 8 | control | `ctrl` | `controls` +284, 68, 100 | +296 | device, control `0x905B90` |
| 9 | light_fixture | `lifi` | `light fixtures` +308, 84, 500 | +320 | device, `0x908990` |
| 10 | sound_scenery | `ssce` | `sound scenery` +332, 80, 256 | +344 | `0xAC7C40` |
| 11 | crate | `bloc` | `crates` +1188, 76, 1024 | +1200 | none |
| 12 | creature | `crea` | `creatures` +1292, 52, 128 | +1304 | none |

Total 5,176 placements (asserted). Palette elements are 48 bytes; the tag index is at +12. Scenario `light volumes` (+356) are **not** objects (§6).

### 1.3 The placement datum `[tag]` + how each field is used `[read: object_placement_data_new_from_scenario_object M 0x8E5620]`

Common head (all types):

| Offset | Field | Use |
|---|---|---|
| +0 | `type` (palette index, short) | NONE or out of range → not created. Palette tag NONE → not created. |
| +2 | `name` (index into `object names`, short) | Named objects are always created (§1.5) and bound in the name list (max 640). |
| +4 | `placement flags` | `0x1 not automatically`; `0x10/0x20/0x80` lock type / transform / name to env. object (§1.8); `0x40 never placed` → not created; `0x100 create at rest` → placement-data flag `0x8`. |
| +8 | `position` | copied. |
| +20 | `rotation` (euler yaw, pitch, roll) | → forward, up (`M 0x423280`). |
| +32 | `scale` | ≤ 0 → 1.0 (`M 0x8E6D80`). |
| +36 | word flags (`mirrored`) | not read by this function. |
| +38 | `manual bsp flags` | bit per BSP; used when `bsp policy` = manual. |
| +40 | object id: `unique id` +40, `origin bsp index` +44 (short), `type` +46, `source` +47 (0 structure, 1 editor) | identifier of the object; type must equal the block's type (assert). |
| +48 | `bsp policy` (0 default, 1 always placed, 2 manual bsp placement) | §1.4. |
| +50 | editor folder (short) | not read by the game. |

Permutation data, only for biped, vehicle, weapon, scenery, crate (type mask `0x847`):

| Offset | Field | Use |
|---|---|---|
| +52 | `variant name` (string id) | placement variant. |
| +56 | `active change colors` (bits primary…quaternary) | copied. |
| +60..+72 | four `rgb_color` | converted to real rgb, copied. |

Per-type extras:

| Type | Fields (offset) | Use `[read]` |
|---|---|---|
| biped, vehicle | `body vitality` +76, flags +80 (`dead`, `closed`, `not enterable by player`) | `unit_place 0x88AE70`: vitality > 0 overrides; `not enterable` → unit flag 0x1000; `dead` → the unit is killed at placement (a corpse). Vehicle `closed` → plays the closed state (`0x8D3E50`). |
| weapon | `rounds left` +76, `rounds loaded` +78, flags +80 (`initially at rest`, `does accelerate`) | `0x8A35F0`: sets magazine; at rest → object set at rest, otherwise z += 0.05. |
| equipment | flags +52 (same two) | `0x8A8110`, as weapon. |
| scenery | `Pathfinding policy` +76, `Lightmapping policy` +78, `pathfinding references` +80, `valid multiplayer games` +94 | `scenery_place 0x901670` reads only pathfinding. `Lightmapping policy` is not read by `scenery_place` nor by the lightmap lookup (§2.6); other readers were not searched. `valid multiplayer games`: see below. |
| machine / control / light fixture | device: `power group` +52, `position group` +54, flags +56 (`initially open (1.0)`, `initially off (0.0)`, `can change only once`, `position reversed`, `not usable from any side`) | §10. |
| machine | flags +60, `pathfinding references` +64 | flag remap into machine flags (`0x904ED0`). |
| control | flags +60, `DON'T TOUCH THIS` +64 | `0x905B90`. |
| light fixture | `color` +60, `intensity` +72, `falloff angle` +76, `cutoff angle` +80 | copied to the object at +472, +484, +488, +492 (`0x908990`). No reader traced. |
| sound scenery | volume type +52, height +56, distance bounds +60, cone angles +68, outer cone gain +76 | copied to the object (`0xAC7C40`). |
| crate, creature | none | |

Scenery multiplayer filter `[read]`: when a game engine is running and `valid multiplayer games` is neither 0 nor 0x7FF, the scenery is created only if its bit for the running game type is set: ctf (engine 1) bit 0, slayer (2) bit 1, oddball (3) bit 2, king (4) bit 3, juggernaut (7) bit 4, territories (8) bit 5, assault (9) bit 6, medic (11) bit 7, vip (12) bit 8, infection (13) bit 9, headhunter (6) bit 10.

Placement-data flag `0x8` is set for every biped, vehicle, machine, crate and creature created from the scenario (mask `0x1883`), and for other types only by `create at rest`.

### 1.4 Runtime BSP policy `[read: scenario_object_get_runtime_bsp_policy M 0x8E4B20]`

| `bsp policy` field | `source` | Result |
|---|---|---|
| always placed | any | 0 "follows the object" |
| manual bsp placement | any | 2 "manual flags" |
| default | structure | 1 "origin BSP" |
| default | editor, `origin bsp index` NONE, or type ∈ {biped, vehicle, weapon, equipment, garbage, crate, creature} (mask `0x181F`) | 0 |
| default | editor, otherwise (scenery, machine, control, light fixture, sound scenery with an origin BSP) | 1 |

Whether an object belongs in BSP *b* (`M 0x8E4CC0`): policy 0 → by the object's own BSP and `bsp transition volumes` (`M 0x8E7050`); 1 → `origin bsp index == b`; 2 → `manual bsp flags & (1 << b)`.

### 1.5 What is created, and when `[read]`

"Always created" (`scenario_object_is_always_created M 0x8E6DF0`, `object_type_is_always_created 0x8E4C20`): the placement has a name; or its type ∈ {biped, vehicle, weapon, equipment, garbage, machine, control, crate, creature} (mask `0x199F`); or it is scenery whose `model` has `new damage info` (destructible).

| When | Function | Creates |
|---|---|---|
| Map load | `object_placement_create_global_objects(game mode, skip_existing)` `M 0x8E5500`, called from the game's map-load routines `M 0x468670` (game.cpp ~851, also places scenario lights) and `M 0x4682A0` (~871) | Types 0→12 in order, elements in block order. Created iff `not automatically` clear **and** (always created **or** named **or** runtime policy ≠ 1). With `skip_existing`, a placement whose object already lives is skipped. |
| BSP becomes active | `object_placement_initialize_for_new_structure_bsp` `M 0x8E59D0` ("placing objects on bsp") → `object_placement_reconnect_scenario_objects 0x8E62E0`, then `object_placement_create_bsp_objects 0x8E4F50` (skipped only when two cinematic/saved-game predicates `0x4D3B00 && 0x4D4BF0` hold) | For every placement with no live object: created iff unnamed, not always-created, `not automatically` clear, and (policy manual → flag bit of this BSP; otherwise `origin bsp index` is NONE or this BSP). In practice: unnamed non-destructible scenery, light fixtures and sound scenery of this BSP. |
| BSP switch | `object_placement_structure_bsp_changed(new)` `M 0x8E5A50` | Each parentless scenario object that does not belong in the new BSP: unnamed and not always-created → deleted; otherwise disconnected from the map (hidden, flag `0x8000000`) and reconnected when it belongs again. |

Common gates in `object_new_from_scenario` (`M 0x872550 → 0x8725D0`): `type` not NONE; the name not already bound to a live object; `never placed` clear; palette tag present; scenery game-type filter. Then `object_new` (`0x870DF0`), then `object_type_place` (`0x8D99F0`) runs each `place` in the inheritance chain, then the name is bound.

So a static preview of BSP *b* shows: every placement without `not automatically` / `never placed`, minus scenery / light fixtures / sound scenery whose origin BSP (or manual flags) is another BSP, minus named and always-created objects only when the game would have hidden them for not belonging in *b*.

Order of systems at BSP activation (game systems table `M 0xBCA8D8`, 73 × 40 bytes; slot 5 = new structure BSP): objects (`0x87AFC0`: re-place objects in clusters, build fake lightprobes §2.5) → breakable surfaces → decals (`0x5781D0`) → effects → decorators (editor only, §4) → sound → **object_placement** → ai (`0xA01860`) → havok → precomputed_lighting (`0x56F440`: empties `sbsp.precomputed lighting`) → portal activation.

### 1.6 Names and parents

- `object names` (+116, 36 bytes: name, type +32, placement index +34). Type and index are filled at postprocess (`M 0x8E6F70`) `[read]`.
- The placement datum has **no parent field** `[tag]`. Attachment of placed objects to each other is not done at placement `[read: no attach call in 0x8725D0 / place functions]`; scripts do it `[inferred]`.
- Children that exist (held weapons, attachments) follow their parent for lighting and fade (§2.2, §9).

### 1.7 Multiplayer items: `netgame equipment` `[read: game_engine_spawn_netgame_equipment M 0x4A71A0, update 0x4B7210 (game_engine.cpp)]` `[tag: 152 bytes]`

Not created by object placement. The running game engine spawns them from its update, so they stand on the map only once a multiplayer game runs.

| Offset | Field | Use |
|---|---|---|
| +0 | flags: `levitate`, `destroy existing on new spawn` | `levitate` → object set at rest (only when the spawned definition is the collection's own pick). |
| +4..+10 | `type 0..3` (game type list) | entry applies if any matches the running game type (`0x4B66C0`). |
| +14 / +16 / +18 | spawn time, respawn-on-empty time, respawn timer starts | respawn logic. |
| +20 | `classification` (weapon, primary light land … powerup) | classes 1–7 let the variant's vehicle-set settings (variant +205..+211) substitute or remove the vehicle; 8/9 grenade/powerup rules. |
| +64 | `position` | |
| +76 | `orientation` (euler) | |
| +88 | `item/vehicle collection` (`itmc` or `vehc`), index +100 | item picked from the collection (`0x470830`), vehicle from `0x470A60`. |

`starting equipment` (+452) is read at player spawn (`M 0x46F410`); `player starting profile` (+380) by `unit_add_equipment` and `0x4D3580`. Neither places an object at load. `netgame flags` (+428) are objective points; no object is created from them by the readers found.

`[tag]` ascension: 33 netgame equipment, 84 netgame flags, 68 player starting locations, 0 weapons / bipeds / vehicles placements, 4 machines, 7 scenery, 1 crate.

### 1.8 Environment objects become scenario placements `[read: scenario_structure_objects_create M 0x544370, _sync 0x546670 (scenario_definitions.cpp 3920–4052); sbsp postprocess 0x4C0210]`

- `sbsp.environment objects` (+376, 104 bytes: name, rotation quaternion, translation, `palette_index`, `unique id` +64, `exported object type` +68 (group tag), `scenario object name`) with `environment object palette` (+364, 36 bytes: definition, model). They are objects exported with the BSP source file.
- At scenario load each one without a matching placement gets a placement element appended to the block of its exported type: placement flags `|= 0xB0` (lock type, transform, name to env. object), object id = (env object's `unique id`, this BSP, type, source = structure). Existing "structure" placements (source 0) are re-synced.
- They are then ordinary objects (default policy + source structure → origin-BSP objects). There is no separate renderer for them. The call from `scenario_postprocess` is `[inferred]` (same file; `0x545630` / `0x545E40` called right after the merge were not followed).
- `[tag]` ascension sbsp: 3 environment objects (e.g. `antenna01?machine`, exported type `mach`, palette definition `…\antenna.scenery`). 05a `machines[4]`, `[5]`: placement flags `0xB1` (`not automatically` + the three locks).
- **Negative, second method** (round 1 used displacement + size immediates): every call of `tag_block_get_element` with element size 104 / 36 / 60 / 64 was collected (third push before the call), and the calling functions scanned for the sbsp displacement. Readers of `environment objects`: the three above only. Readers of `sbsp.markers` (+340, 60): **none**. Readers of the `sbsp.decorators` block (+780, 64): **none**. Scope: all functions in `M`; a reader that walks the block without `tag_block_get_element` would be missed.

---

## 2. Object lighting inside a level

### 2.1 The record the shaders read `[read: rasterizer_get_color_extern M 0x951B00, rasterizer_get_value_extern 0x9525F0, rasterizer_set_render_lighting 0x9159C0]`

`g_current_render_lighting` (`M 0x1B9D350`) points at a render lighting record: 16-byte header (+0 object index) + an 80-byte **lighting** block + change colours.

| Record offset | Lighting offset | Field |
|---|---|---|
| +16 | +0 | ambient colour (rgb) |
| +28 | +12 | shadow direction |
| +40 | +24 | accuracy (length of the sampled incident vector) |
| +44 | +28 | lightmap-shadow opacity |
| +48 | +32 | primary (direct) colour |
| +60 | +44 | primary direction |
| +72 | +56 | secondary (indirect) colour |
| +84 | +68 | secondary direction |
| +100 | | four change colours (pixel32), count at +116 |

Externs served from it (runtime extern index → value). Scales `M 0xEB9F20..2C` (ambient, direct, indirect, specular) are 1.0 in the image; no writer was found for the first two.

| Extern (tag name) | Runtime index | Value |
|---|---|---|
| `LIGHTMAP object direct vector` | colour 14 | record +60 |
| `LIGHTMAP object direct color` | colour 15 | +48 × direct scale |
| `LIGHTMAP object indirect vector` | colour 16 | +84 |
| `LIGHTMAP object indirect color` | colour 17 | +72 × indirect scale |
| `LIGHTMAP object specular color` | colour 23 | clamp01(+48 × shader `lightmap specular brightness`) × specular scale |
| `LIGHTMAP object specular color times one half` | colour 35 | clamp01(+48 × 0.5 × brightness) × specular scale |
| `LIGHTMAP object ambient color` | colour 24 | clamp01(+16 × (1 + shader ambient bias `M 0x1B9D368`)) × ambient scale |
| `LIGHTMAP object env brightness` | value 23 | clamp01(luminance(+16 × ambient scale + +48 × direct scale)); **1.0 when the pointer is NULL** |
| `GLOBAL lightmap shadow darkening` | value 22 | `M 0xEB9CAC` = 1.0 |

**NULL pointer** → every colour/vector above is (0, 0, 0): the rgb of the constant the pointer at `M 0xE411A0` names, which holds argb (1, 0, 0, 0).

### 2.2 Where an object's record comes from `[read: render_object_prepare M 0x6C07C0 (render_lod_new.cpp), render_object_get_lighting 0x6B5880 (render_objects.cpp)]`

Per visible object and frame, `render_object_prepare` copies 80 bytes from `render_object_get_lighting(object, pixel_radius)` into the object's record (+16). Sources, in order:

| # | Condition | Lighting |
|---|---|---|
| 1 | object flag `0x1000000` | the single global "cinematic lighting" record (`M 0x87A150`), written only by script commands (`0x867020` ambient, …) `[inferred: callers are in the script-function area]`. |
| 2 | object +208 (fake lightprobe index) ≠ NONE | `sbsp.object fake lightprobes[i]` +8 (§2.5). |
| 3 | otherwise | the cached render state of the **ultimate parent** (`render_object_get_cached_state 0x6B5000`), updated by §2.3. A child copies its parent's result. So first-person arms, held weapons and passengers use the holder's lighting. |
| 4 | no free render state | computed directly, uncached. |

A new render state starts with `render_lighting_default` (`M 0x69DC80`), the same constants the previewer uses today as its stand-in:

| Field | Value |
|---|---|
| ambient | 0.09 |
| primary colour | 0.12 |
| secondary colour | 0.09 |
| accuracy, shadow opacity | 0.4, 0.4 |
| primary direction | unit vector from yaw 0, pitch −1.2566 rad (−72°) |
| secondary direction | −primary |
| shadow direction | primary |

That default is also what the sky draw and effects pass (`0x69DC80` callers: sky, particles, UI models).

### 2.3 Sampling and interpolation over time `[read: render_object_update_cached_lighting M 0x6B5300]`

- Resample interval by projected radius in pixels: > 400 → every 6 ticks; > 200 → 12; > 100 → 18; > 50 → 30; > 10 → 90; else 120. Skipped while the object has moved less than 0.05 wu since the last sample.
- A sample is a 20-byte **radiosity**: incident vector (float3, length = accuracy), diffuse colour (pixel32), lightmap colour (pixel32) (§2.4). On failure the previous value stays.
- Interpolation (enabled, `M 0xEB923C` = 1): first sample, or a gap of more than one frame → snap. Otherwise t = clamp((speed − 0.15) / 29.85, 0, 1); a stationary object keeps its current value (machines excepted); moving: direction moves toward the new sample at rate t × 0.01, the two colours at t × 0.5 per update.
- Then `object_lighting_from_radiosity` (§2.4) writes the 80-byte block.

### 2.4 The sample and the mapping `[read: object_lights.cpp — get_radiosity M 0x8FF190, sample rays 0x8FD7E0, sample surface 0x8FDB70, sky 0x8FEA40, from_radiosity 0x8FC300, apply_global_lighting 0x8FCD70]`

**Rays.** From the object position, offset 0.001 against the ray:

| Case | Rays (world units) |
|---|---|
| default | one: (0, 0, −10) |
| object flag `search cardinal direction lightmaps on failure` (definition flag bit 1, or datum flag `0x2000`) | five, in order: (−10,0,0), (10,0,0), (0,−10,0), (0,10,0), (0,0,−40); on failure the single down ray is tried too |

Requires `render_lightmaps_available`. **Without lightmaps the function returns "success" without writing a sample**, so the mapping runs on the state's untouched radiosity (zero if datum memory is cleared at allocation — `[inferred]`, `datum_new 0x4A2BB0` initialiser not read).

**Surface hit on structure** (`0x8FDB70`): transparent part → fail. Otherwise:

| Output | Source |
|---|---|
| lightmap colour | cluster, or instance with `lightmapping policy` per-pixel: the lightmap bitmap texel at the hit's interpolated lightmap UV (`0x900600`, bitmap from `cluster render info` / `instance render info`). Instance with per-vertex policy: interpolated bucket vertex colour (`0x8FFF90`). |
| incident vector | interpolated per-vertex incident radiosity of the hit triangle (`0x900A10`). |
| diffuse colour | the surface shader's base map sampled at the hit UV (`0x8FFEB0`); (0.5, 0.5, 0.5) when unavailable. |

A hit on another **object** (standing on a vehicle or scenery) samples that model's PRT / per-vertex data instead (second half of `0x8FDB70`; not reduced here).

**Sky fallback** (`0x8FEA40`) when the rays fail, only for: vehicles of type human plane or alien fighter, bipeds in state 2 (`0x8B0170`), creatures with flag `0x10`. Direction = normalised sum of the directions of the sky's `lights` that have a `radiosity` element; colour = those lights' radiosity colours blended by power; a ray 100 wu toward the lights that is blocked replaces the colour with the sky's `outdoor ambient color` (+72). No lights → `outdoor ambient color`, direction normalise(−1,−1,−1). Diffuse = 0x555555.

**Mapping.** The tag is `scenario.global lighting` (+1212), else `globals.default global lighting` (+492): group `chocolate_mountain` (`gldf`), block `lighting variables` (160 bytes). The element used is the one whose `object affected` has bit (object type + 1) or bit 0 (`all`).

With L = lightmap colour + `Lightmap brightness offset`, D = diffuse colour, a = accuracy, n̂ = normalised incident vector, f(x) = the element's mapping function:

```
primary colour   = clamp(L, primary.min, primary.max)            * f_primary(a)
primary dir      = -exclude(n̂, primary."exclusion angle from up")      // |z| limited to cos(angle), xy rescaled to unit length
secondary colour = ( clamp(L, sec.min_lightmap, sec.max_lightmap) * clamp(D, sec.min_diffuse, sec.max_diffuse) * a²
                     + clamp(L, primary.min, primary.max) * (1 − a²) ) * f_secondary(a)
secondary dir    = rotate_about_up( exclude(n̂, angle), sec."z axis rotation" )
ambient          = clamp(L, amb.min, amb.max) * f_ambient(luminance(L)) * 1.4 * (1 − (0.1a + 0.6))
shadow dir       = −n̂, with z forced ≤ −0.75 then renormalised
shadow opacity   = f_shadows( clamp(2 * luminance(D), 0, 1) )
accuracy         = a
```

All three colours are finally clamped to [0, 1].

Two inputs above are `[inferred]` because the decompiler dropped the arguments: that the secondary rotation angle is `z axis rotation`, and that the shadow function's input colour is D. The rotation axis is taken to be world up.

**Hard-coded fallback** when there is no tag or no element for the type (`0x8FC300`): exclusion angle 15° (`M 0xEB9258`), secondary rotation 5° (`0xEB9268`); D' = clamp(D, 0.25, 0.75);

```
primary   = L * (0.4 + 0.05a)
secondary = ( L*(1−a²) + 2*clamp01(2*L*D') * a² ) * (0.4 − 0.05a)
ambient   = L * (1 − (0.1a + 0.6)) * (0.7 + (k − 0.7)*luminance(L)),  k = 1.18 for biped/vehicle/weapon, else 0.75
shadow dir = normalise(−n̂ with z doubled);  shadow opacity = 1
```

Not settled in the fallback: the 15 reaches the exclusion helper (`M 0x8FFBF0`) with no degree-to-radian step visible, where the tag path multiplies by π/180; and the link between "type ≤ 2" and k is by adjacent variables. Treat both as `[inferred]`.

`[tag]` Both kit scenarios have `global lighting` = NONE; `globals.globals` → `globals\global_lighting_default.chocolate_mountain`, 2 elements; element 0 affects biped + creature: primary 0..1, exclusion 10°, secondary diffuse 0.25..0.75, rotation 5°, ambient min 0.06, each function 68 bytes. Three more `gldf` tags ship (`dark`, `brighter_mid`, `multiplayer`).

### 2.5 Fake lightprobes `[read: objects_build_fake_lightprobes M 0x87B760 (objects.cpp ~11465), object_build_fake_lightprobe 0x8FF3A0]`

- Built **at BSP activation, in the tag build**, not stored: `sbsp.object fake lightprobes` (+768, 92 bytes: object id 8 bytes, lighting 80 bytes) is resized to the number of live objects whose definition has `use static massive lightmap sample`; each gets its index at object +208.
- One probe = N × N rays of length 4 × bounding radius over a yaw/pitch grid (pitch from −1.335 rad across 0.85π), each sampled as §2.4 with override direction, each mapped with the **hard-coded** path for type 0; ambient, primary and secondary colours and the directions are averaged; accuracy is set to 0.1. N is the integer square root of a count the decompiler lost.
- It runs in the `objects` system, before `object_placement` creates this BSP's own objects (§1.5); only objects already alive get a probe then. A second caller (`0x867990`) was not read.
- `[tag]` the block is empty in both kit BSPs, as expected.

### 2.6 Which lightmap-layer implementation an object draws with `[read: render_visible_section_get_lightmap_mode M 0x6C2830, scenery_find_lightmap_object_index 0x901120, render_object_prepare]`

The lightmap instance index of an object is `scenery +312` for scenery, NONE (2047) for every other type.

Scenery index lookup, at scenery creation: definition has a model with a render model, and the **scenery tag's** `lightmapping policy` (+260) ≠ `Dynamic`; then the first `ltmp.lightmap groups[0].scenery object info[i]` (12 bytes: unique id, origin BSP, type, source, render model checksum) whose object id equals the object's **and** whose checksum equals the render model's (+8).

| Situation | Mode → implementation |
|---|---|
| Lightmaps available, scenery with an index, checksum matches, bucket loaded (`scenery object bucket refs[i]` → `geometry buckets`) | 1 per-vertex (`lightmap_pervertex_*`; streams as instances, round 1 §3.3) |
| Lightmaps available, object with no index (all non-scenery, and scenery without an entry) | 2 dynamic (`lightmap_dynamic_*`) with the §2.2 record |
| Lightmaps available, index present but checksum mismatch or bucket not loaded | 3 default lighting |
| No lightmaps, object flag `0x1000000` | 2 |
| No lightmaps, otherwise | 3 |

PRT (render layer 5): set for an object only in the camera collection when its render model has `prt info` (+160) with loaded data (`render_object_compute_lod 0x6C18F0`, effect bit `0x40`); LOD is then capped at 4. Its SH lighting comes from `ltmp…lighting environments` (220 bytes: sample point +0, red/green/blue SH at +12/+48/+84, mean incoming direction +164) `[read: prt_sample_lightprobes M 0x6CA4C0]`: none → a white directional light pointing (0,0,−1); one → that one; several → the nearest to the object, blended toward the nearest one lying on the far side of the object by the projection fraction.

`[tag]` 05a `bsp_00` lightmap: 197 scenery object info, 197 bucket refs, 32 geometry buckets, 5 lighting environments; `bsp_01`: 9 / 9 / 12 / 0; ascension: 0 / 0 / 7 / 0.

### 2.7 Structure with no lightmap (round 1 open item 1) `[read: visibility_collection_submit_clusters M 0x57B070 → render_visible_section_add 0x6C20D0; rasterizer_visible_section_render 0x949950]`

Clusters are submitted with a **NULL** lighting pointer, and the draw calls `rasterizer_set_render_lighting(section.lighting)` unchanged. In mode 3 the structure therefore receives black for every `LIGHTMAP object …` colour and vector and 1.0 for `env brightness` (§2.1). Instances were not re-read `[inferred same]`.

---

## 3. Object shadows ("lightmap_shadows", frame step 7) `[read: render_lightmap_shadows M 0x6BB480, collect 0x6B8BA0, per object 0x6BA7F0, alpha 0x6B66A0 (render_objects.cpp ~522)]`

| Item | Rule |
|---|---|
| Runs when | `GLOBAL lightmap shadow darkening` > 0, lightmaps available, toggle `M 0xE95345` = 1, layers 10 and 11 enabled, and not in a cinematic unless `0x12335E7`. **No lightmap → no object shadows.** |
| Who casts | Visible objects, parentless, with object flag `0x10000` clear, by the definition's `lightmap shadow mode` (+24): `default` → bipeds and vehicles only; `never`; `always`. A child asks its ultimate parent. At most 32 collected, then sorted/limited (`0x6DEE90`, `0x6DF410(…, 4, 0.005)`, not read). |
| Alpha | shadow fade (§9) × lighting shadow opacity (+28); dead bipeds fade out after 2 s; × (1 − active camo); dropped when ≤ 0.09. |
| Direction | the object's lighting **shadow direction** (+12), i.e. from the lightmap sample, not from a light. |
| Method | A fake orthogonal light over the object's bounding sphere (extent factors `0xEB9F30` = 2.0, `0xEB9F34` = 1.0); render layer 10 "shadow buffer generate" for the caster (list 2), then layer 11 "shadow buffer apply" over receiving geometry, blend factor = alpha. Light flags: bit 2 and bit 4 set. |
| Passes | generate implementation from `render_light_get_shadow_generate_implementation_index 0x6BA410` (−1, 2, or 0 / 1 / 3 by light flags 4, 5, 6; what its two arguments mean was not traced); apply from `render_light_get_shadow_apply_implementation_index 0x6BA100`. |
| Creatures | a blob shadow instead (`0x6BC220`, collision ray), drawn with fixed render states. |
| Resolution | not found: the value passed (`M 0xEB9CB0`) is 1.0; the shadow-buffer size is set in `0x947870` / `0x9487F0`, not read. |

---

## 4. Decorators

| Question | Answer |
|---|---|
| Which placement data | **`scenario.decorators[0]`** (+1280, 64 bytes) with `scenario.decorator palette` (+1316). `decorators_get_placement_definition` `M 0x6B0840` is the only accessor (9 callers). The `sbsp.decorators` block and reference have no reader (§1.8 negative). `[tag]` both kit BSPs: reference NONE. |
| Resource | `scenario_decorators_resource` (`decorator`, `decorator palette`), merged as §1.1. |
| Do loose tags hold drawable data | Yes: `cache blocks[i].cache block data[0].placements` (24 bytes each), `groups`, `cells`. `[tag]` 05a: 280 cache blocks, 443 groups, 432 cells, grid origin (−224, −224, 224), 64 cells per dimension, palette of 3 sets. Ascension: none. |
| Cells | An octree: leaf cells are 8 wu cubes; root = `cell count per dimension` × 8 wu, centred on `grid origin`; `cells` elements hold 8 child indices, cache block index, group count, group start `[read: 0x6CFFA0, 0x6D0900]`. |
| Culling | `decorator_visibility_gather` `M 0x6D07E0`: box = camera position ± **40 wu**, clipped to the view's bounds; leaf cells tested against the six frustum planes as spheres of radius 4√3; at most **256** visible cells. No per-placement distance fade was found in the model path. |
| Stage | `render_submit_decorators` (round 1) adds them to primitive list 0 with the layers of the set's shader; they draw inside the normal layer passes. |
| Lighting | Baked in the record; the draw sets the render lighting pointer to NULL. In the game nothing relights them: `decorators_initialize_for_new_structure_bsp` `M 0x6B0A50` does work **only in the editor** (relights via `0x6B1E20` → `0x6B33F0` lightmap samples). |

Record as read by the model draw (`rasterizer_decorator_models_draw` `M 0x94AE50`; the previewer already builds these):

| Offset | Bits | Meaning |
|---|---|---|
| +0 | 0–2 | class index (set `classes`) |
| | 3–8 | permutation index |
| | 16–19 | scale fraction s/15: size = (1−s)·perm.min + s·perm.max |
| | 20–31 | normal, 3 × 4 bits, each n/15·2−1 |
| +4 | 0–9, 10–19, 20–31 | position in the cell: x, y = v·8/1023, z = v·8/4095, added to the cell's minimum corner |
| +8 / +12 | | tint colour, lightmap colour (`0x6AEF00`) |
| +16 | 0–10, 11–21, 22–31 | light direction: x, y = v/2047·2−1, z = v/1023·2−1; negated when z ≥ 0 |
| +20 | float in the model path | lighting scale: w = clamp((value − set `lighting min scale`) × set field +16) |

Each model placement uploads five vertex-constant rows at register 203.

---

## 5. Decals

| Step | Rule |
|---|---|
| Source | `scenario.decals` (+476, 16 bytes: `decal type` palette index +0, `yaw` char +2, `pitch` char +3, `position` +4) and `decal palette` (+488). Resource `scenario_decals_resource`. |
| At sbsp load, game only | `structure_bsp_postprocess` `M 0x4C0210` (structure_bsp_definitions.cpp ~771): empties `sbsp.runtime decals` and every cluster's runtime-decal range; sorts the scenario decals; for each with a palette tag, direction = (yaw × π/127, pitch × π/254), finds its cluster, and appends a runtime decal (16 bytes: position moved 0.1 wu back along the direction, palette index byte +12, yaw +14, pitch +15); cluster +136 = first index, +138 = count. Skipped in the editor. This is why the block is empty in loose BSPs. |
| At run time | `structure_runtime_decals_update_for_pvs` `M 0x5F8E20` (decals system slot 8, not in the editor): a cluster **entering** the PVS creates each of its runtime decals with `decal_new` `M 0x573250`(decal tag, position, direction, scale 1.0); a cluster **leaving** deletes them (`0x577AA0`). |
| Geometry | `decal_new` projects onto structure and builds clipped triangles (`M 0x576310`, decals.cpp ~3334); layer = decal tag `layer` (0–6), must be < 7. |
| Lightmap | For layers 0–1 the build samples the lightmap colour at the hit (`lightmap_color_at_collision M 0x8FD5A0`), but that function returns 0 on every path, so its luminance branch never runs. |
| Draw | The seven decal stages of round 1 §1.3, per visible cluster. |
| Tag fields | `[tag: decal, 188 bytes]` flags, `type`, `layer`, `max overlapping count`, `next decal in chain`, `radius` (0 → 0.125), colour bounds, lifetime, decay, `bitmap` +144. Which the build reads was not reduced. |

`[tag]` 05a: 10 decals, palette 8. Ascension: 0 decals, palette 6.

---

## 6. Lights

| Thing | Stored | At run time |
|---|---|---|
| Scenario lights | `scenario.light volumes` (+356, 108 bytes) + `light volumes palette` (+368, `light` tags). Not objects. | `lights_place_scenario_lights` `M 0x8EDE70` (lights.cpp 654), once at map load. |
| Light fixtures | objects (type 9), §1.3 | Created per BSP like scenery. Their lights are the definition's object attachments `[inferred]`; the placement's colour / intensity / angles are stored on the object and no reader was traced. |
| Structure lights | none in sbsp | baked only. |
| Sky lights | `sky.lights` | lens flares (round 1); radiosity for the sky fallback (§2.4). |

Scenario light element, in memory `[tag]`: head as §1.3; device data +52; `type` +60 (sphere, orthogonal, projective, pyramid), flags +62 (`custom geometry`, `cinematic_only` = 0x4), `lightmap type` +64 (use light tag setting, dynamic only, dynamic with lightmaps, lightmaps only), half life +68, light scale +72, `target point` +76, width +88, height scale +92, field of view +96, falloff distance +100, cutoff distance +104.

Creation rule `[read: light_new_from_scenario M 0x8EB8E0]`:

```
create = !(light.flags & "no illumination")
if create and placement."lightmap type" == "lightmaps only":  create = (game mode is 4 or 5)
if light has a lens flare (reference +152 set):               create = true
```

Created lights take position +8 and orientation from the rotation. The aim direction is `target point − position`, replaced by the forward axis when it is zero or, for light types failing the predicate `M 0x6B9540`, when it is more than 60° off forward. `cinematic_only` sets a datum flag. Only the placement's own `lightmap type` is tested; the light tag's `default lightmap setting` is not consulted here.

How a dynamic light lights structure and objects is `render_lights` (round 1 step 9, layers 9–14), not re-read. First-person models get their own pass over layers 11, 14, 12, 13 per light (`M 0x6D1000`).

`[tag]` 05a: 28 placements, palette `…\flickering_blue.light`, `…\lightmap_warm_sphere.light`; element 0: sphere, `custom geometry`, lightmap type 0. Ascension: 2 placements, 1 palette entry.

---

## 7. Effects and ambient things

| Thing | Finding |
|---|---|
| Sound scenery | Object type 10; BSP-bound unless named or always placed. No visual. |
| Creatures | Object type 12 placements; always created. |
| Flocks | `scenario.flocks` (+1252, 148 bytes), read by 11 functions in ai_flocks.cpp; re-initialised at BSP activation (`M 0xA32AC0`, last call of the AI system's BSP routine). Spawn rule not read. `[tag]` 05a: 2. |
| Weather | round 1 §9. |
| Wind | `scenario\wind.cpp` `M 0x4BB530–0x4BBEC0`, 5 functions, not read. |
| Cloth, antenna, liquid | object widgets (`objects\widgets\*.cpp`), per object. |
| Looping effects on placements | through object attachments; no scenario-level effect block was found among the placement readers. |
| Environment objects | become ordinary placements, §1.8. |
| `sbsp.markers` | no reader (§1.8). |
| Detail objects | `sbsp.detail objects`; not read. |

---

## 8. AI and scripted spawns `[read: squads_place_initially_placed M 0xA2C620 (caller 0xA01B20, ai.cpp), squad_place 0xA291C0 (squads.cpp ~1770)]`

- At game start every squad whose `flags` has **`0x1000` (`initially placed`)** is placed: `squad_place(squad, NONE, 0xFFFF, 0, 0)`.
- Count: easy and normal → `normal diff count` (+44); heroic → the mean of the two; legendary → `insane diff count` (+46). Actors spawn at `starting locations` (100 bytes: position +4, facing +20, flags +28, character / weapons / vehicle indices, seat type +42); squad `0x2000` marks spawned vehicles not enterable by the player.
- Everything else is `ai_place` from scripts.
- `[tag]` 05a: 197 squads; flags 0 on 178, `0x2000` on 14, `0x300` (blind, deaf) on 5; **none initially placed**. Ascension: 0 squads.
- Players: `player starting locations` + profiles, at spawn. Not read.

A static preview that follows the game shows no AI in 05a.

---

## 9. Draw distance, LOD, fade `[read: render_lod_new.cpp — render_object_compute_lod M 0x6C18F0, render_lod_from_distance 0x6BFDA0, render_object_compute_fade 0x6BFB90]` `[tag: model +80..+116]`

Distance d = |camera − object centre| × a runtime scale (`M 0x11EDB4C`, not initialised in the image; set per view).

| Item | Rule |
|---|---|
| LOD cutoffs | `model` `reduce to L1…L5` (+92..+108) when valid (L1 > 0, non-increasing), else 10, 8, 6, 4, 2. |
| LOD index | first i with d > cutoff[i]: 0 super low … 5 super high (d ≤ L5). Hysteresis of one level against last frame (fractions 0.2 / 0.8). |
| Overrides | object flag `0x80000` → 5; first person → 4; dead biped → d × 1.7; clamped to a global maximum; ≤ 4 with PRT. |
| Model alpha | `disappear distance` (+80) > 0: d ≥ it → 0 and the object is not submitted; between `begin fade distance` (+84) and it → linear; else 1. Both zero → never fades. |
| Shadow alpha | by `shadow fade distance` (+116): super high → cutoff L5, high → L4, medium → L3, low → L2, super low and never → no fade. Fades linearly over 7 × bounding radius past the cutoff; ≤ 0.095 → 0. |
| Children | use the ultimate parent's model values. |
| Overlay effects chosen here | shield / overshield shaders from `new damage info[0]`, active camo, hologram shader (+328) by function. |

---

## 10. Devices at rest `[read: device_place M 0x8A9160, device_groups_initialize_for_new_map 0x8AADA0, device_update 0x8AA4F0 (devices.cpp)]`

- Device groups are created at map load from `scenario.device groups` (+248, 40 bytes: name, `initial value` +32, flags +36 bit 0 `can change only once`).
- Placement: `power group` NONE → a private group with value 1.0, or 0.0 with `initially off (0.0)`; else the scenario group. `position group` NONE → private group with value 1.0 when `initially open (1.0)`, else 0.0; else the scenario group.
- The device's power (+312) and position (+324) are set **directly** to the group values at placement (no travel), the two animation channels are bound (position track, power-and-overlay track), and the first update writes the position into the position channel.
- So at load a door or lift shows its `position` animation at fraction = its position group's `initial value`, or 1 / 0 from `initially open`. `position reversed` and `not usable from any side` become device flags 1 and 2.
- `[tag]` 05a: 5 device groups (`gondola_01`, initial value 0), 7 machines (one with position group 4), 2 controls.

---

## 11. Kit data check

| Block | 05a_deltaapproach | ascension |
|---|---|---|
| scenery / palette | 326 / 54 | 7 / 10 |
| bipeds / palette | 25 / 7 | 0 / 0 |
| vehicles / palette | 4 / 8 | 0 / 0 |
| equipment / palette | 45 / 2 | 0 / 0 |
| weapons / palette | 34 / 15 | 0 / 5 |
| machines / palette | 7 / 4 | 4 / 3 |
| controls / palette | 2 / 2 | 0 / 0 |
| light fixtures | 0 | 0 |
| sound scenery / palette | 36 / 12 | 1 / 2 |
| crates / palette | 160 / 17 | 1 / 1 |
| creatures | 0 | 0 |
| light volumes / palette | 28 / 2 | 2 / 1 |
| decals / palette | 10 / 8 | 0 / 6 |
| decorator palette; cache blocks / groups / cells | 3; 280 / 443 / 432 | 0; 0 / 0 / 0 |
| device groups | 5 | 0 |
| object names | 114 | 1 |
| squads; flocks | 197; 2 | 0; 0 |
| netgame equipment; flags; starting locations | 0; 0; 2 | 33; 84; 68 |
| structure bsps | 3 | 1 |
| sbsp env objects / markers / runtime decals / fake lightprobes | 1 / 0 / 0 / 0 (`bsp_00`) | 3 / 0 / 0 / 0 |

Values confirmed against the fields above: 05a `scenery[0]`: type 6, name 41, flags 0, scale 0 (→ 1.0), `manual bsp flags` 0x0001, id (2108424209, origin BSP 0, scenery, editor), `bsp policy` manual, variant `no_door`. Ascension scenery: source editor, policy default, origin BSP NONE on 4 of 7 (created at map load) and 0 on 3 (created with the BSP).

Left to the load-time build, absent from loose tags: `sbsp.runtime decals` (§5), `sbsp.object fake lightprobes` (§2.5), structure-object placements (§1.8), object-name type/index.

---

## 12. Round 1 open items

| Round 1 # | Status |
|---|---|
| 1 mode 3 constants | Closed for clusters: NULL lighting → black colours, env brightness 1.0 (§2.7). |
| 3 template `layer` → render layer | Closed `[read: shader_template_layer_to_render_layer M 0x6C4020]`, table below. |
| 11 decorator source | Closed: scenario (§4). |
| 15 environment objects, markers | Closed by a second method (§1.8). |
| 16 lightmap shadows | Mostly closed (§3); buffer size and the caster limiter open. |
| 13 lightmap mode 4 | No producer in the mode function, re-read. |
| 2 bucket `cache data` | Still open: mode 1 requires a "bucket loaded" test (`M 0x528A60`) not followed. |

| Tag `layer` | Render layer | | Tag `layer` | Render layer |
|---|---|---|---|---|
| 0 texaccum | 1 | | 10 bloom | 17 selfibloomination |
| 1 environment map | 8 | | 11 fog | 16 |
| 2 self-illumination | 7 | | 12 sh prt | 5 |
| 3 overlay | 2 | | 13 active camo | 18 |
| 4 transparent | 15 | | 14 water edge blend | 6 water alpha masks |
| 5 lightmap (indirect) | 3 | | 15 decal | 20 |
| 6 diffuse | 12 lightaccum diffuse | | 16 active camo stencil modulate | 19 |
| 7 specular | 13 lightaccum specular | | 17 hologram | 21 |
| 8 shadow generate | 10 | | 18 light albedo | 14 |
| 9 shadow apply | 11 | | | |

---

## 13. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | What an object's record holds in a level **without** lightmaps: the sampler returns success without writing, so the mapping runs on untouched state memory. | Read sampler, updater, state creation; the datum initialiser (`M 0x4A2A80`) was not read. |
| 2 | Does `tool` merge resources when building a cache, and does a Sapien save strip inline blocks? | Game and Sapien load paths read; Sapien save read to the split; `tool` not in this round's databases. |
| 3 | Reader of scenery placement `Lightmapping policy` (+78). | Not read by `scenery_place` or the lightmap lookup; no wider search. Lightmapper-only is a guess. |
| 4 | Object-on-object lighting sample (PRT / per-vertex branch of `0x8FDB70`). | Seen, not reduced. |
| 5 | Shadow buffer size, caster limit, light set-up (`0x947870`, `0x9487F0`, `0x6DF410`). | Call sites only. |
| 6 | Fake lightprobes for objects created after the `objects` BSP step; second caller `0x867990`. | Order of systems read; caller not. |
| 7 | Readers of light-fixture colour / intensity / angles (object +472..+492). | Writer only. |
| 8 | Decal build: which `decal` fields, radius, rotation, chain, overlap rejection. | Creation path and lightmap branch only. |
| 9 | Flock spawn, wind, detail objects, light volumes (`rasterizer_light_volumes.cpp`). | Located, not read. |
| 10 | How Sapien shows scenario decals and relights decorators. | Game's editor branches seen; Sapien functions not read. |
| 11 | Mode 1 "bucket loaded" test and bucket `cache data`. | As round 1. |
| 12 | The LOD distance scale `M 0x11EDB4C` and the global maximum LOD. | Uses read; writers not. |
| 13 | The call from `scenario_postprocess` into the structure-object functions. | Functions read; link inferred. |

---

## Appendix: functions named in `M` this round

| Address | Name | Source file |
|---|---|---|
| `0x4121F0` | scenario_load | scenario\scenario.cpp |
| `0x542470` | scenario_postprocess | scenario\scenario_definitions.cpp |
| `0x4BD0E0` | scenario_resources_merge | scenario\scenario_resource_definitions.cpp |
| `0x544370` / `0x546670` | scenario_structure_objects_create / _sync | scenario\scenario_definitions.cpp |
| `0x4C0210` | structure_bsp_postprocess | structures\structure_bsp_definitions.cpp |
| `0x462650` / `0x461F70` / `0x45C810` | tag_load / tag_load_internal / tag_group_postprocess | tag_files\tag_groups.cpp |
| `0x8E5500` / `0x8E4F50` | object_placement_create_global_objects / _create_bsp_objects | objects\object_placement.cpp |
| `0x8E59D0` / `0x8E5A50` / `0x8E62E0` | object_placement_initialize_for_new_structure_bsp / _structure_bsp_changed / _reconnect_scenario_objects | same |
| `0x8E5620` | object_placement_data_new_from_scenario_object | same |
| `0x8E4B20` / `0x8E4CC0` / `0x8E6C00` | scenario_object_get_runtime_bsp_policy / object_placement_object_belongs_in_bsp / scenario_object_placed_in_current_bsp | same |
| `0x8E6DF0` / `0x8E4C20` / `0x8E6D80` | scenario_object_is_always_created / object_type_is_always_created / scenario_object_get_scale | same |
| `0x8E6A60` / `0x8E6B20` / `0x8E6F70` / `0x8E71D0` | scenario_get_object_type_scenario_datums / _palette / scenario_placement_postprocess_object_names / object_placement_inside_structure_bsp | same |
| `0x872550` / `0x8725D0` / `0x872D50` / `0x870DF0` | object_new_from_scenario / _internal / object_placement_data_new / object_new | objects\objects.cpp |
| `0x87AFC0` / `0x87B760` | objects_initialize_for_new_structure_bsp / objects_build_fake_lightprobes | same |
| `0x8D8FA0` / `0x8D99F0` | object_type_definition_get / object_type_place | objects\object_types.cpp |
| `0x88AE70`, `0x8A35F0`, `0x8A8110`, `0x901670`, `0x8A9160`, `0x904ED0`, `0x905B90`, `0x908990`, `0xAC7C40` | unit_ / weapon_ / equipment_ / scenery_ / device_ / machine_ / control_ / light_fixture_ / sound_scenery_place | units, items, objects\scenery.cpp, devices |
| `0x901120` | scenery_find_lightmap_object_index | objects\scenery.cpp |
| `0x8AADA0` / `0x8AA4F0` | device_groups_initialize_for_new_map / device_update | devices\devices.cpp |
| `0x8EDE70` / `0x8EB8E0` | lights_place_scenario_lights / light_new_from_scenario | objects\lights.cpp |
| `0x8FF190`, `0x8FD7E0`, `0x8FDB70`, `0x8FEA40`, `0x8FC300`, `0x8FCD70`, `0x8FF3A0`, `0x8FD5A0` | object_lights_get_radiosity / _sample_lightmap_rays / _sample_surface / _sky_radiosity / object_lighting_from_radiosity / _apply_global_lighting / object_build_fake_lightprobe / lightmap_color_at_collision | objects\object_lights.cpp |
| `0x6B5880`, `0x6B5300`, `0x6B5000`, `0x6B66A0` | render_object_get_lighting / _update_cached_lighting / _get_cached_state / _get_lightmap_shadow_alpha | render\render_objects.cpp |
| `0x69DC80` | render_lighting_default | render\render.cpp |
| `0x6BB480`, `0x6BA7F0`, `0x6B8BA0` | render_lightmap_shadows / _shadow_object / _shadows_collect | render\render_lights.cpp |
| `0x6C07C0`, `0x6C18F0`, `0x6BFDA0`, `0x6BFB90` | render_object_prepare / _compute_lod / render_lod_from_distance / render_object_compute_fade | render\render_lod_new.cpp |
| `0x6C20D0` / `0x5790A0` | render_visible_section_add / visibility_collection_submit_object_sections | render\render_visible_geometry.cpp, visibility |
| `0x6B0840`, `0x6B0A50`, `0x6D07E0`, `0x6D0900`, `0x94AE50` | decorators_get_placement_definition / _initialize_for_new_structure_bsp / decorator_visibility_gather / _cell_recursive / rasterizer_decorator_models_draw | decorators, rasterizer\dx11 |
| `0x5F8E20` | structure_runtime_decals_update_for_pvs | structures\structure_runtime_decals.cpp |
| `0x6C4020` | shader_template_layer_to_render_layer | shaders\shaders.cpp |
| `0x4A71A0` / `0x4B7210` | game_engine_spawn_netgame_equipment / _update_netgame_equipment | game\game_engine.cpp |
| `0xA2C620` / `0xA291C0` | squads_place_initially_placed / squad_place | ai\squads.cpp |

Unnamed but cited: `decal_new 0x573250`, decal build `0x576310`, decals BSP reconnect `0x5781D0`, `prt_sample_lightprobes 0x6CA4C0` (pre-existing name), game systems table `0xBCA8D8`, object type table `0xEAB48C`.

MCC Sapien (`S`, nothing renamed): scenario_postprocess `0x56F9B0`, resources merge `0x5EC200`, resource split `0x5ED850`, save `0x4943C7`, release lent blocks `0x5EE3D0`.

2003 names used for orientation (`X`): `object_placement_create_objects 0x1684C0`, `object_placement_data_new_from_scenario_object 0x167840`, `object_placement_inside_structure_bsp 0x1683B0`, `object_placement_determine_bsp_attachment 0x1686A0`, `object_new_from_scenario 0x8D160`, `object_type_place 0x14C6E0`, `object_placement_data_new 0x87690`.
