# Round 3 — Halo 2 Anniversary multiplayer (MCC `halo2amp`): delta against Halo 4

What a previewer built for Halo 4 levels (`1-h4-level.md`, "the H4 report")
must change to draw a Halo 2 Anniversary level. A delta, not a second spec:
anything not listed here was found identical, by the method below.

## Sources, method, marks

| Mark | Meaning |
| --- | --- |
| `[read]` | Read in the H2A build, `~/Halo/halo2amp_mcc/halo2a_tag_test.exe.i64` (stripped; source paths `c:\mcc\release\h2a\…`). Addresses `A 0x…` are H2A, `M 0x…` the Halo 4 MCC build as named in the H4 report. |
| `[defs]` | From `definitions/halo2amp_mcc/*.json` against `definitions/halo4_mcc/*.json`. |
| `[list]` | From the kit's tag inventory `~/Halo/halo2amp_mcc/bin/!public_tags.txt` (23,140 tag paths). It names tags; it holds none. |
| `[inferred]` | Reasoned, not read. |

- **No H2A tag was available.** No shader source, no `rasterizer_globals`, no
  level. Every statement about what H2A tags contain is `[list]` (names only)
  or listed in §5.
- **How "same as Halo 4" was checked.** The Halo 4 *database* was not opened.
  The Halo 4 *exe file* (`~/Halo/halo4_mcc/halo4_tag_test.exe`) was
  disassembled from disk with a script and each function compared with its
  H2A counterpart as a normalised instruction stream: mnemonics, registers,
  immediates, structure offsets, float constants and strings must match;
  code and data addresses are abstracted; call targets are paired by position
  and compared recursively. "Identical" below means that. Scripts:
  `/private/tmp/claude-501/s/040677744439/scratchpad/r3-h2a/bd.py` (and
  `args.py`, `fm.py`, `defdiff.py` beside it).
- **Coverage.** Walking from `c_player_view::render`: 12,000 function pairs,
  10,567 identical. In the renderer's address range (M 0x140840000–0x140920000)
  1,226 pairs: 1,062 identical, 80 differ only in an offset or immediate (TLS
  slots, assert line numbers, surface numbers), 23 by one to three
  instructions, 58 more, 3 could not be paired. Of the H4 report's named
  functions, 137 were paired by the walk (107 identical; the 30 that differ
  are covered below or listed in §5) and 30 more located by search (22
  identical, 8 differing only as noted). Not every one of the 58 changed functions was
  read; those left unread are listed in §5.
- What the comparison cannot see: calls through function pointers, data
  tables (checked separately where named below), and anything H2A does only
  in shader source.

## 0. What a Halo 4 level previewer must change

1. **Nothing in level assembly.** Prefab merge, child-scenario merge,
   lightmap validity test, entry-point selection, lightmap constants,
   atmosphere, camera effects and exposure are instruction-identical (§3).
   The level tag layouts (`scnr` root, `sbsp`, `Lbsp`, `sLdT`, `stli`, `fogg`,
   `atgf`, `cfxs`, `dctr`, `prfb`) are identical `[defs]`.
2. **Shaders are a different set.** 93 of the kit's 369 `material_shader`
   tags do not exist in Halo 4's kit, including a whole `srf_pbr*` family (64
   shaders), new sky shaders and a different water shader (`water_io`); 181
   of Halo 4's 457 are absent `[list]`. The engine's texture slot numbers and
   one constant buffer changed with them (§3.4, §3.7). Everything
   shader-side needs the H2A tags.
3. **Placement element sizes grew by 4 bytes** for every object type with
   multiplayer data (§2). Read by definition, not by Halo 4 offsets.
4. **Decorators are not drawn** by this build's frame (§3.9).
5. **Water**: no ripple simulation, one fixed entry point, no lightmap
   constants, and a new full-screen underwater pass (§3.12, §4).
6. **Constants**: default background `(32, 128, 255)/255` instead of
   `(1, 4, 8)/255`; default shadow mask white; surfaces from index 52 up are
   two lower; bloom is not scaled by resolution; one vector per colour-grading
   LUT instead of two (§3).
7. Indices the previewer uses stay put: explicit shaders 0–239, entry points
   0–39, vertex types, stencil modes 0–45, blend modes (§3.10, §3.11).

## 1. What the kit holds `[list]`

| Item | Count |
| --- | --- |
| Level roots (`levels\sway\ca_*`) | 10: `ca_ascension`, `ca_coagulation`, `ca_lockout`, `ca_relic`, `ca_sanctuary`, `ca_warlock`, `ca_zanzibar`, `ca_forge_skybox01`–`03`; plus 3 `levels\shared\cache` scenarios |
| Scenarios | 71: each root has children by discipline (`_airprobes`, `_audio`, `_decorators`, `_fx`, `_game_objects`, `_gamemodes`, `_spawns`, …) |
| `scenario_structure_bsp` | 135 = 13 level BSPs + 122 prefab bodies; `prefab` 122 (sanctuary 67, zanzibar 36, warlock 11, ascension 8; the other six levels have none) |
| `scenario_lightmap` / `scenario_lightmap_bsp_data` | 10 (all `*_faux_lightmap`) / 13 (one per level BSP, incl. three `_vista` BSPs) |
| Lightmap bitmaps per level BSP | `…_dualvmf_hybrid_pixel_intensity_dxt5`, `_pixel_direction_dxtn`, `_pixel_analytic_dxt5a`, `_vertex_565`, `_vertex_ao_565` (13 each); `_per_object` variants of the first two for 10. **No overlay or refinement bitmap is named**: hybrid refinement is unused `[inferred]` |
| `structure_design` / `structure_seams` / `structure_meta` / `instance_imposter_definition` | 10 / 10 / 13 / 13 |
| `atmosphere_fog` / `atmosphere_globals` / `camera_fx_settings` / `authored_light_probe` | 9 / 9 / 13 / 7 |
| `decorator_set` / `decal_system` / `light` / `cheap_light` / `lens_flare` / `light_cone` | 18 / 236 / 68 / 183 / 142 / 11 |
| `material` / `material_shader` | 1,845 / 369 (276 paths shared with Halo 4): 155 material shaders, 180 explicit (Halo 4 181), 37 fx, 8 decal, 5 screen |
| `scenery` / `crate` / `device_machine` / `effect_scenery` | 61 / 516 / 31 / 2; 9 sky scenery under the levels |
| `planar_fog_parameters`, `scenario_wetness_bsp_data`, `shader_water` | 0 each |

## 2. Group and definition diff `[defs]`

**Group sets are the same**: 264 groups, identical tag codes. No group exists
in only one game. 213 groups are identical in every struct, block, array,
enum and data definition; 51 differ. (The per-struct `flags` number differs
by a small amount on most structs in both directions and was ignored; it
looks like a registration index `[inferred]`.)

Identical, of the groups a level touches: `scenario_lightmap`,
`scenario_lightmap_bsp_data`, `scenario_structure_lighting_info`,
`structure_design`, `structure_seams`, `structure_meta`, `prefab`,
`instance_imposter_definition`, `streamingzoneset`, `atmosphere_fog`,
`atmosphere_globals`, `camera_fx_settings`, `area_screen_effect`,
`authored_light_probe`, `wind`, `rain_definition`, `weather_globals`,
`planar_fog_parameters`, `scenario_wetness_bsp_data`, `ssao_definition`,
`decorator_set`, `light`, `lens_flare`, `cheap_light`, `light_rig`,
`render_model`, `imposter_model`, `bitmap`, `render_water_ripple`,
`shader_water`, `scenery`, `crate`, `biped`, `vehicle`, `giant`, `creature`,
`device`, `device_terminal`, `device_dispenser`, `effect_scenery`,
`sound_scenery`, `lightmapper_globals`, `game_performance_throttle`.

| Group | Change | Consequence for drawing |
| --- | --- | --- |
| `scenario` | Root struct unchanged: 2,428 bytes, every field at the Halo 4 offset (`structure bsps` +164, `skies` +220, `zone sets` +256, `decals` +920, `atmosphere` +1388, `camera fx palette` +1400, `scenario cluster data` +1424, `new lightmaps` +1868, `decorators` +1936). | None. |
| | `scenario_multiplayer_object_struct` 180 → 184 bytes: `spawn device group`, `device power group (Multiplayer)`, `device position group (Multiplayer)` (three `char_block_index` → `device groups`) and 1 pad inserted after field 27. | Placement elements grow by 4: scenery 384 → 388, crate 380 → 384, machine 392 → 396, control 384 → 388, biped 372 → 376, vehicle 388 → 392 (`vehicle data` +372 → +376), weapon 372 → 376, equipment 344 → 348, effect scenery 344 → 348, dispenser 376 → 380. `object data` (+4), `permutation data` (+160), the per-type datum and the start of `multiplayer data` keep their offsets. |
| | `scenario_device_struct`: fields renamed `power group (Single Player)`, `position group (Single Player)`. `multiplayer_object_placement_spawn_flags` gains bit 6 `despawn using device groups`. `map_variant_palette` max 20 → 16; palette entry and variant gain a `display description` string id. | A machine's pose can come from the multiplayer device group. |
| `object` | `multiplayer_object_flags`: Halo 4's bit 5 `inherit owning team color` is gone; `boundary volume doesn't kill immediately` moves from bit 6 to bit 5. | Team-colour inheritance flag does not exist. |
| `material` (and each group embedding one: `decal_system`, `particle`, `light_cone`, `light_volume_system`, `tracer_system`, `vision_mode`, `model_dissolve_definition`) | `materialFlags` gains bit 2 `allways own lightprobe (weapons only)`; bits 0, 1 unchanged. | Object lighting override (§3.13). |
| `render_method_definition` | `entry_point_enum`: 0–39 identical; Halo 4's 40 `depth_to_rgba_pack` absent. | No renumbering. |
| `material_shader`, `global_pixel_shader`, `global_vertex_shader` | Block maxima `k_number_of_entry_points + 8` 49 → 48 and `× 2` 82 → 80. | 40 entry points. |
| `rasterizer_globals` | The `explicit shaders` explanation lists 0–239 with identical text; 240 is `decorator edit` (Halo 4: 240 `D3D11 ripple update`, 241 `D3D11 ripple render`). Struct unchanged. | §3.10. |
| `performance_throttles` | Flags lose bit 16 `disable decals` and bit 17 `disable dynamic lights`; bits 0–15 unchanged. | The bits the frame reads (13 decorators, 14 instance occlusion) are unchanged. |
| `effect` | Root gains `lightprobe height` (real); 104 → 108 bytes. | Effect lighting sample point (not traced). |
| `device_machine`, `device_control` | `machine_flags` gains bit 7 (gear animation); `control_triggers` gains 6 options. | Animation only. |
| `scenario_structure_bsp` | Two Havok data maxima 32 MiB → 64 MiB. | None. |
| `material_shader_bank`, `pixel_shader`, `vertex_shader`, `compute_shader`, `global_cache_file_pixel_shaders` | Compiled-shader block maxima 10,240 → 20,480. | None. |
| `item` (672 → 680), `weapon`, `equipment`, `unit`, `model`, `projectile`, `globals` and 19 gameplay / UI groups | Gameplay fields and enums (dual wielding, damage reporting, spawn settings, …). | None for drawing; object tag offsets after the inserts shift. |

The engine's own tables agree with the definitions `[read]`: entry-point
names A 0x1424789C0 (40 entries, then the next enum), vertex-type names
A 0x1423249F0 (55 entries, identical to Halo 4's M 0x142323400).

## 3. Behaviour, item by item

### 3.1 Frame order and stages `[read]`

`c_player_view::render` A 0x1408B3240 / M 0x1408B63C0: 1,091 instructions in
both, **238 calls in the same order**; 6 instructions differ (the stride and
base of a per-user array, and four +8 offsets in a game-state struct). So the
stage table of the H4 report §1 holds as written, with these callee changes:

| Stage (H4 report §1) | H2A |
| --- | --- |
| 5 single-pass lighting: decorators | The call is still there (same throttle bit 0x2000); the function draws nothing in normal play (§3.9). Imposters identical (`c_imposter_renderer::render` A 0x14089F800). |
| 9 shadow mask | `render_fullscreen_shadow_buffer` A 0x1408B5070 identical except the clear when nothing wrote the mask: ARGB **0xFFFFFFFF** (Halo 4 0xFF00FFFF), so the default mask is r 1, g 1, b 1. |
| 11 static lighting | `render_static_lighting` A 0x1408B5770 identical except the default clear: ARGB **0x002080FF** (r 32, g 128, b 255; Halo 4 0x00010408). Zone-set flags bit 3 / bit 4, `sky clear color` (+400) and the map-id 12000 / 12100 → 0 rule are unchanged. |
| 14 water ripples | `animate_water_ripples` is an empty function: the call lands on the shared empty stub A 0x140007360. Stage dropped. |
| 14 water | Changed (§3.12); adds an underwater pass (§4). |
| 13, 17 first-person passes | Two helpers differ by a call each (A 0x1408B4B10, A 0x1408B4D20). Not level. |
| All others | Identical: `render_albedo` A 0x1408B4780, `c_structure_renderer::render_albedo` / `render_static_lighting`, `c_object_renderer::render_albedo` / `render_static_lighting` / `render_z_prepass` / `submit_and_render_sky`, `apply_lightmap_shadows_to_single_pass` A 0x1408B2440, `RenderScreenspaceLights`, `render_effects`, `RenderDecals` A 0x14025A410, `render_transparents` A 0x1408B5BF0, `render_lens_flares`, `render_screen_shaders`, `render_2d_game_elements`, `setup_and_clear_initial_targets`, `setup_targets_static_lighting`, `setup_states_for_pass`. `RenderShadowedTransparents` differs in one bound constant (63 → 95). |

**Stages MCC Halo 4 does not draw** — same in H2A, checked as follows; the
H4 report's caveat about indirect indices applies equally (23 of H2A's 78
`set_explicit_shaders` call sites pass a computed index, against 24 of 79).

| Stage | Check |
| --- | --- |
| SSAO | None of the 101 surface names contains `ssao`; explicit 97, 98, 154 are an immediate at no call site. |
| Cloud shadows | Explicit 75 at no call site; the shadow-buffer function is identical to Halo 4's apart from the clear colour. |
| Rain, splash ripples | Explicit 122–127 at no call site; the frame's calls are those of Halo 4. |
| Planar fog, wetness | Explicit 142, 121 at no call site; no added call in the frame. `[list]` 0 planar-fog and 0 wetness tags. |

### 3.2 Render targets `[read]`

Table A 0x1424A74D0 (Halo 4 M 0x1424A6000), 0x58 bytes per entry: **101
surfaces against 103**. `_surface_aux_water_interaction_height` (52) and
`_slope` (53) are gone, so **every index from 54 up is two lower**:
`atmosphere_fog_table_buffer` 52, `patchy_fog_buffer0/1` 53 / 54,
`volume_fog` / `_small` / `_small_temp` 55 / 56 / 57, `shadow_variance`
65 / 66, `fxaa` 67. Indices 0–51 are unchanged (`shadow_mask` 2,
`depth_stencil` 7, `accum_LDR` 12, `albedo` 13, `normal` 14, bloom chain
19–23 and 42–44).

Descriptors are byte-identical per name except: the two light-shaft
temporaries (47, 48) are DXGI 28 `R8G8B8A8_UNORM` instead of 11
`R16G16B16A16_UNORM`; the two Forge lightmap shadow surfaces are format 40
instead of 45; four entries have a renumbered flag word. Format, size and
flags of 2, 7, 12, 13, 14 and the bloom / exposure / fog surfaces are
unchanged.

### 3.3 Structure: entry point from the lightmap instance record `[read]`

Same as Halo 4.

| Function | A | Result |
| --- | --- | --- |
| `select_mesh_entry_point_for_pass` | 0x1408CB840 | identical (224 instructions) |
| `update_cluster_instance_stream_and_determine_lighting_attributes` | 0x140899450 | identical but one assert line number (240) |
| `render_cluster_mesh_part`, `render_instance_part`, `draw_visible_structure`, `draw_one_io`, `render_cluster`, `SetBspForStructureRendering`, `SetAnalyticLightConstants`, `part_is_renderable`, `part_is_renderable_for_pass`, `render_mesh_part`, `render_mesh_part_default`, `render_submit_vertex_streams`, `material_submit` | 0x140896EA0, 0x140897800, 0x140896280, 0x1408960A0, 0x140896A40, 0x140895830, 0x1408955C0, 0x1408C9BE0, 0x1408C9C90, 0x1408CA160, 0x1408CA2E0, 0x1408A82B0, 0x1408A80F0 | identical |
| `render_instance_mesh_part` | 0x140897270 | Halo 4 skips the per-draw fade setter when its 11th argument is 1; H2A always calls it. Otherwise identical. |
| `GetIsLightmapBspDataTagValid`, `GetAreLightmapBitmapsPresent`, `GetLightmapBSP`, `scenario_lightmap_find_bsp_handle`, `scenario_structure_bsp_has_valid_lightmap_for_bsp_type`, `structure_bsp_get_render_geometry_or_lightmap_geometry`, `reset_bsp_cached_data` | 0x140173560, 0x140173540, 0x140174590, 0x1401746C0, 0x14018A550, 0x14018A410, 0x140899250 | identical |

So the seven validity conditions, the `Lbsp +316` geometry switch and the
record rule (per-vertex block / probe block / analytic light index) carry
over, **including the trap that the definitions name `Lbsp` +296…+315 in the
wrong order** (the code reads the same offsets and the definition is the
same).

### 3.4 Lightmap constants and texture slots `[read]`

- Constants: `SetLightmapCompressionConstants` A 0x1408C2F30 identical (105
  instructions: the 512/511 and −1/511 factors, width from the short at
  `Lbsp +304`). `SetPerBspLightmapConstants`, `SetLightmapSHConstants`,
  `set_lightmap_vmf_constants`, `SetupVertexLightmapCompressData`,
  `setup_default_lighting`, `GetAnalyticLightData`,
  `s_dual_vmf_basis::SetDefaultLighting` identical.
- The shader half of the decode (`vmf.fxh`) is in the tags: not checked (§5).
- **Texture slots are six lower** (`submit_engine_texture` A 0x1408C9380 and
  its call sites):

| Texture | Halo 4 slot | H2A slot |
| --- | --- | --- |
| G-buffer albedo / normal (engine externs 1 / 2) | 22 / 23 | 16 / 17 (shadow mask 18 `[inferred]`) |
| lightprobe direction / colour / analytic | 25 / 26 / 28 | 19 / 20 / 22 |
| sharpen falloff | 27 | 21 |
| overlay macro / micro / refinement | 29 / 30 / 31 | 23 / 24 / 25 |
| per-vertex data / AO (vertex shader) | VS 0 / 1 | VS 0 / 1 |

  The same `Lbsp` references feed them (+60, +76, +92, +108, +124, +140,
  +156, +172) and they are still bound only when the analytic reference is
  set. A previewer that binds by name is unaffected; one that copied Halo 4's
  numbers is not.
- `setup_structure_lighting_for_pass` A 0x1408C4270 passes "true" where
  Halo 4 passes `pass != 7` to `SetShaderConstantsForFloatingShadow`
  (A 0x14088BD70, which also gains one extra condition): the cascade
  transform is submitted in pass 7 too. No effect with floating shadows off.

### 3.5 Prefab merge at load `[read]`

Same as Halo 4. `PrefabBuilder::AddExternalReferencesToBSP` A 0x14014D0C0 is
identical (1,369 instructions), as are
`structure_bsp_handle_external_references` A 0x140156350,
`append_render_geo_to_render_geo`, `add_instance_to_clusters`,
`AddEnvironmentObjectsToBSP`, `structure_bsp_check_prefab_materials`,
`structure_bsp_build_instance_groups` and the group's preprocess /
postprocess-on-sync. In the 241 functions they reach, 6 differ, each by one
or two instructions (jump-table offsets, an assert line, one unidentified
limit 0x20EC → 0x212B in M 0x14010CC40).

### 3.6 Child scenario merge `[read]`

Same as Halo 4. `ScenarioLayerTree::LoadAndMerge` A 0x1401ADB10 (216),
`MergeChildrenRecursive` A 0x1401AE160, `LoadHierarchy` A 0x1401ADE90,
`ScenarioTagMerger::Merge` A 0x14056A460 and `BlockMerge` A 0x140568D20
(691) are identical; their callees differ only in jump-table offsets.

### 3.7 Exposure, bloom, tone curve, colour grading, composite `[read]`

Identical: `setup_camera_fx_parameters` A 0x1408B6FB0,
`c_camera_fx_values::update` A 0x140873720, `choose_valid_parameter`, both
`calculate_new_value`, `get_illum_render_scale`,
`c_camera_fx_settings::postprocess` A 0x140871F60, `set_defaults`
A 0x1408733C0, `setup_render_target_globals_with_exposure` A 0x1408563D0,
`downsample_generate`, `gaussian_blur`, `RenderLightShaftBuffer`,
`screen_effect_sample`, and `postprocess_player_view` A 0x1408BD640 (one
constant id). So source selection, the 0.669 exposure scale, the stops
arithmetic, the tag fix-ups and the code defaults are Halo 4's.

| Step | H2A difference |
| --- | --- |
| Bloom intensity (`postprocess_bloom_buffer` A 0x1408BCA00) | **No resolution scale.** Halo 4 multiplies by `clamp(921600 / (w·h), 0, 1)` above 1280×720; H2A does not. The `hdr_bloom_intensity` switch and the tag offsets (intensity +0x218, large / medium / small colours +0x22C…) are unchanged. |
| Colour grading (`SetColorGradingParameters` A 0x1408BAC90) | **One vector per LUT**: id 0x620000 + k = `((N−1)/N per axis, weight)`, LUT texture on slot 8 + k. Halo 4 also sets 0x620002 + k = `(0.5/N per axis, 0)`; H2A does not. Whether the H2A shader adds the half texel itself is in the tags. LUT choice and cross-fade logic otherwise as Halo 4. |
| Tone curve (`SetFilmicToneCurveParameters` A 0x1408BAF10) | Identical maths; the constants go to 0x620002 (Halo 4 0x620004). |
| Final composite (`postprocess_final_composite` A 0x1408BCD80) | Constant buffer 0x62 is two vectors shorter in front (0x40620007 for Halo 4's 0x40620009); FXAA target is surface 67; two added branches serve the screenshot surfaces 10 / 11 only. |

### 3.8 Fog `[read]`

Same as Halo 4 apart from surface numbers. Identical:
`sample_atmosphere` A 0x140888EF0, `AccumFog` A 0x14090C3E0,
`GenerateShaderFunctionTables`, `calculate_screen_fog_LUT_constants`
A 0x14090CCD0, `precalculate_runtime_constants`, the fog-light builder, the
dumpling weight, both `fogg` postprocess functions,
`c_patchy_fog::evaluate_shader_constants`. `render_screen_atm_fog`
A 0x140888990 (227 instructions), `submit_default_atmosphere`
A 0x1408892C0, `RenderFogVolumes` A 0x1408B2190, `render_volume_fog`
A 0x1408B5E60 and `render_patchy_fog` A 0x14090F190 differ only in the
surface numbers of §3.2. Explicit 128, 56 and 25 are used at the same sites.
`enable_atmosphere` A 0x140888480 gains a null check.

### 3.9 Decorators `[read]`

**This build does not draw placed decorators.**

- `c_structure_renderer::render_decorators` A 0x1408F6A60 is 309 instructions
  against Halo 4's 583. The per-cluster loop is gone: no read of the sbsp's
  `decorator sets` (+684) or `decorator instance buffer` (+696), no shader
  chosen from the set, no sun or wind constants.
- The Halo 4 helpers only that loop used have no counterpart in the H2A
  image: the set → explicit-shader lookup (M 0x140884790), the per-LOD draw
  (M 0x1408F9E20), the instance-buffer bind (M 0x1408A5BB0) and
  `setup_wind_constants` (M 0x1416B39D0). The three "decorators drawn"
  counters are zeroed each frame and read by the stats printer
  (A 0x1408F63E0) but incremented by nothing.
- What the function still does: fetch the wind, set states, and — only when
  the byte A 0x143C7E588 is set, which nothing in this exe writes — draw an
  **edit overlay** with explicit shader **240**: straight from
  `scenario.decorators[0].sets[].placements[]` (set 28 bytes, placement 80),
  one draw per placement, for placements within 8 world units of a brush
  point (A 0x143C7E568) and 100 of the camera.
- The load side is intact: the BSP-connect builder is identical to Halo 4's
  (A 0x1401528B0 / M 0x1401572A0, 1,807 instructions), as are the three other
  functions that read `decorator_set`.
- `[list]` the kit has 18 `decorator_set` tags, `*_decorators` child
  scenarios on six levels, and `explicit_shaders\decorators\decorators_edit`.
- Not known: whether the retail game draws them (only this exe was read),
  and what sets the overlay byte (Sapien has no database).

For the previewer: skip decorators to match this build, or draw them the
Halo 4 way from the same data (the Halo 4 decorator shader indices 47,
70–73, 82, 203 keep their names in the H2A list) as a labelled extra.

### 3.10 Explicit shader table

- `[defs]` Indices 0–239 carry the same names. H2A ends at 240 `decorator
  edit`; Halo 4 has 240 / 241 for the ripple shaders.
- `[read]` Immediate indices at the call sites (78 H2A, 79 Halo 4) are the
  same set with the same site counts — including 25, 46, 56, 61, 116, 117,
  118, 128, 144, 152, 212 — except: H2A adds 58 (one site, §4) and 240 (one
  site); Halo 4's two uses of 241 are gone. The function that picks **187 and
  204** for screen-space lights is identical (A 0x1408DBCB0 / M 0x1408DE5C0).
  `set_explicit_shaders` A 0x1408A73F0 is identical.
- **No index shift.** What each element references, the element count and
  which are empty need the `rasterizer_globals` tag. `[list]` the Halo 4-only
  shader tags are `explicit_shaders\water\d3d11_ripple_update`,
  `d3d11_ripple_render`, `explicit_shaders\effects\vision_screen` and the
  legacy `rasterizer\shaders\water_ripple`; the H2A-only ones are
  `explicit_shaders\water\ca_under_water` and
  `explicit_shaders\decorators\decorators_edit`.

### 3.11 Entry points, vertex types, state enums `[read]`

| Enum | Result |
| --- | --- |
| Material entry points | 0–39 identical by name (engine table and definitions); 40 does not exist. Selection code identical (§3.3). |
| Vertex types | 55, identical. |
| Stencil modes (A 0x1408557A0) | 58 modes against 59. Modes 0–45 identical case for case, including 9 and 25; modes 46–57 use mask 0x53 instead of 0x4E; Halo 4's mode 58 is gone. |
| Blend modes (A 0x140854FE0) | 25 in both; the per-mode table is identical. |
| Passes | Same numbers: every pass constant in the frame function is unchanged. |

### 3.12 Water `[read]`

| Topic | H2A |
| --- | --- |
| Part list | `update_water_structure_part_list` A 0x14089ECF0 and `GetMaterialIsWater` A 0x1408A7CE0 identical: cluster parts flagged `is water surface` whose material's shader has `is_water`. The geometry build (A 0x1404E0950, the 192-byte triangle records) is identical but an assert line number. |
| Ripples | Gone: no interaction surfaces, an empty `animate_water_ripples`, none of Halo 4's ripple update / render functions. |
| Entry point | `material_submit(material, vertex type 18, entry **2**, pass 11)` always (A 0x14089DC70); Halo 4 uses 2 or 4 by ripple state. |
| Lightmap | `render_water` A 0x14089DFD0 (388 instructions, Halo 4 536) no longer calls `SetLightmapCompressionConstants`, `setup_structure_lighting_for_pass` or the per-vertex-stream check. |
| Passes | Still depth then colour over the part list, compute tessellation with explicit 239 (`Dispatch(ceil(triangles / 64), 1, 1)`, level cap 4), a copy of surface 12 bound on slot 12, `ps_pixel_size` 0x3B0000, constants 0x870000–4 and 0x860000–1, cull mode 2 / 3. The part's index start is also sent as a float in 0x9A0003. Halo 4's "clear indirect" step is absent. |
| Camera underwater | The surfaces are **not drawn**; the underwater pass of §4 runs instead. |
| Shader | `[list]` Halo 4's `water`, `water_lighting`, `water_complete` are absent; H2A has `materials\water\water_io`, `water_io_relic`, and ordinary surface shaders named for water (`srf_ca_water_zan`, `srf_ca_skybox_water`). 42 materials have "water" in the name. |

### 3.13 Object lighting entry `[read]`

`static_probe` selection is Halo 4's (§3.3). The object lighting setup
(A 0x1408C3750 / M 0x1408C3F30, 646 against 643 instructions) is identical
but for one new argument: bit 0x400 of the visible object's flags, which
switches off two of the conditions under which an object takes a shared
probe. It matches the new material flag `allways own lightprobe (weapons
only)` `[inferred from the name; the setter of the bit was not traced]`.
`c_object_renderer::render_static_lighting` A 0x1408F4780 is identical.

### 3.14 Other level-side code `[read]`

Identical: sky choice and draw (`GetSkyObjectFromBspIndex` A 0x14046ED90,
`GetOrCreateSkyObjectFromScenarioSkyIndex` A 0x14046EB30,
`submit_and_render_sky` A 0x1408F5310, the camera-attach function),
`DecalManager::RenderDecals` / `CreateFromScenario` /
`InitializeForNewStructureBSP`, `MaterialSubmitDynamicCubemap` and both
cubemap lookups, `get_wind_definition` and `s_wind_definition::update`,
`render_floating_shadows` A 0x14088DCE0, `c_lightmap_shadows_view::render`,
the scenario postprocess, lens flares. The floating-shadow cascade builder
(A 0x14088AAF0) adds a debug box draw.

## 4. H2A-only features that draw

| Feature | Evidence | What it does |
| --- | --- | --- |
| **Underwater screen pass** | `[read]` A 0x14089DD90, called from `render_water` when the camera is in a water volume | `set_explicit_shaders(58, 16, 0, 0)`; copies surface 12 and binds the copy on slot 12 and depth (surface 7) on slot 13; target surface 12, no depth, colour write RGB, no blend; one full-screen quad. Constants: 0x870000–3 inverse view transform and 0x870004 window rectangle (as water), 0x3B0000 pixel size, **0x900000** = camera position, **0x900001** = `(fog murkiness × 1.442695, fog colour r, g, b)` from `structure_design.water instances[]` (+32, +20…+28) of the volume the camera is in (defaults 0.8 and (0.1, 0.2, 0.12)). Explicit 58 is the slot both games' lists call `water ripple`; that H2A's tag points it at `ca_under_water` is `[inferred]`. |
| **Decorator edit overlay** | `[read]` §3.9 | Editor only. |
| **Own-lightprobe material flag** | `[defs]` + `[read]` §3.13 | Objects (weapons) lit by their own probe. |
| **Default background colour** | `[read]` §3.1 | (32, 128, 255)/255 where nothing draws and the zone set does not override. |
| **New shader families** | `[list]` | `srf_pbr*` (64 shaders, none in Halo 4: `srf_pbr`, `_clip`, `_grime`, `_rock*`, `_foliage*`, `_glass`, `_covenant`, `_forerunner`, `_ca_terrain*` with macro colour / paint-rough / world-blend variants), 12 sky shaders (`srf_ca_skybox_pbr`, `_cloudlayer`, `_terrain`, `_water`, `_6texcombine`, `_halo`, …), `water_io`, `srf_energy_sword`, three particle shaders. Absent from H2A: 181 Halo 4 shaders, among them 37 of the 65 blinn-named ones, the `srf_char_*`, `srf_fi_*`, `srf_layered_*`, `srf_env_*` families, `srf_foliage`, `srf_foliage_vertex`, the decal shaders `base_alpha*`. |

Nothing else was found: the string sets of the two images differ by 754
(H2A-only) and 492 (Halo 4-only) of about 114,000, and outside the items
above the differences are gameplay, UI, achievements and diagnostics.

## 5. What needs real tags (or was not settled)

1. **Shader source** embedded in the `material_shader` tags: the register
   layout behind the six-slot shift and the shortened buffer 0x62; whether
   the lightmap decode in `vmf.fxh` is Halo 4's; how the composite samples
   the LUT without the half-texel vector; the lighting model of `srf_pbr*`
   and which G-buffer values it writes; `water_io` and whether its entry
   positions are Halo 4's (stub, compute, 2 / 3 …); `ca_under_water`;
   `decorators_edit`.
2. **`rasterizer_globals`**: the explicit shader block — count, what 58 and
   240 reference, which elements are empty; `material textures[0]`.
3. **Which shaders the levels use** and how many materials sit on each; which
   materials set the new flag.
4. **`Lbsp` contents**: record shapes and counts, the flags in use
   (floating shadows, simplified irradiance, hybrid refinement — the bitmap
   names suggest none), bitmap formats and sizes, the +296…+315 values,
   stale checksums.
5. **Prefab merge verified on data** for the four levels with prefabs
   (merged instance count against `Lbsp.instances`), as was done for Halo 4.
6. **Scenario facts**: child trees and which child holds which palette, zone
   sets and their clear flags, `default sky` per BSP, cluster atmosphere /
   camera-fx values in `scenario cluster data` against the sbsp.
7. **Water**: which cluster meshes carry water parts; `structure_design`
   water instances (fog colour, murkiness) per level.
8. **Decorators**: set types and placement counts — and, from outside the
   tags, whether the retail game draws them.
9. **Not read in this round** (changed functions off the level path or
   judged minor): the hologram renderer; surface creation
   (A 0x1408BEA70); the imposter vertex-buffer builder (A 0x1404DDF10); five
   lens-flare helpers and the dynamic-light list builder (A 0x1408D8FB0),
   each a few instructions different; the legacy `render_method` submit path;
   the blendshape path of `render_mesh_part`; the tail of
   `c_water_renderer::setup_for_frame` that fills constant 0x860001. The
   material constant-buffer fill was read only far enough to see that H2A
   moves three inlined copies into functions (A 0x1408C82F0, 0x1408C85B0,
   0x1408C8B20).
10. **Retail MCC**: only the tools exe was read, as for Halo 4.

## Appendix: process notes

- Seven H2A functions do not decompile ("function frame is wrong"), among
  them `c_player_view::render`, the final composite and the object lighting
  setup. They were not redefined; they were read by the instruction
  comparison and from disassembly.
- 142 functions were named in the H2A database with the names the H4 report
  uses (`c_class__method`), plus `c_water_renderer__render_underwater_screen_pass`
  and `c_water_renderer__render_water_part`, which are descriptive names of
  mine. The database was saved and closed.
- An IDAPython call of mine crashed the first IDA session (a null
  decompiler result dereferenced). Nothing had been changed at that point.
  The unpacked working files the crashed session left beside the database
  were moved to
  `/private/tmp/claude-501/s/040677744439/scratchpad/r3-h2a/crash-leftovers/`
  so the database would open cleanly; the `.i64` itself was untouched until
  the final save.
