# Halo 3: ODST (MCC) — how drawing a level's world differs from Halo 3

Research round 1, ODST delta. Scope: everything in a level that is not a placed object
(structure clusters, instanced geometry, lightmaps, sky, atmosphere, camera effects, water,
cubemaps, structure decals, zone sets), plus ODST-only world features.

## 0. Sources, method and evidence tags

| Tag | Meaning |
|---|---|
| `[read]` | Read from disassembly. ODST addresses are in `~/Halo/halo3odst_mcc/atlas_tag_test.exe.i64` (image base `0x140000000`) unless marked *tool*. The Halo 3 side is the Ares decompilation, cited `file:line` under `/Users/camden/Source/MonkeyNuts/Ares/source/`. |
| `[tag]` | Seen in a kit tag (`~/Halo/halo3odst_mcc/tags`, `~/Halo/halo3_mcc/tags`) with `blam-tag-shell`. |
| `[def]` | Seen in the definition JSON (`definitions/halo3odst_mcc/<group>.json` against `definitions/halo3_mcc/<group>.json`). |
| `[hlsl]` | Seen in the kit's `shaders\*.hlsl_include` source (extracted from both kits and diffed after stripping CR/NUL). |
| `[inferred]` | A conclusion not read directly. |

Method notes that bound every negative below:

- Definitions: all 187 groups common to both kits were compared field by field (structs, block
  maxima, enum and flag options), ignoring `source_file`, struct `flags` and GUIDs. 121 groups
  show a semantic difference; only the level-related ones are tabled.
- Shader source: 373 Halo 3 and 620 ODST `hlsl_include` tags. 357 names are shared: 234 are
  identical, 123 differ. 16 names are Halo 3 only, 263 ODST only.
- Engine: no Halo 3 database was opened. "Same as Halo 3" always means "the ODST function was
  decompiled and compared with the named Ares function".
- `atlas_tag_test` is a tag build: lightmap data is reached through `Lbsp` tag references, not
  the inline cache block Ares reads. Where that matters it is said.
- **Direction of "newer".** ODST's 2009 code is newer than Halo 3's, but the Halo 3 MCC build
  carries later MCC-era additions that ODST MCC does not (SSAO, colour grading, light shafts,
  soft-fade, misc-attribute animation, patchy-fog soft fade, lens-flare rework, instanced
  geometry `not for render`). Differences run both ways and both are reported.

## 1. The differences that matter (short list)

| # | Difference | Kind |
|---|---|---|
| 1 | Clusters can be lit per vertex: `render_cluster_mesh_part` switches `static_per_pixel` to `static_per_vertex` when the cluster's lightmap entry names a per-vertex block. Halo 3 has no such branch. | ODST engine |
| 2 | A BSP's lightmap is chosen between two blocks of `scenario_lightmap` (`per-pixel lightmap BSPs`, then `per-vertex lightmap BSPs` as fallback). Halo 3 looks up one. | ODST engine |
| 3 | Instance fade is a separate `stipple` entry point (index 18) drawn into stencil bit 0 before the real draw; Halo 3 MCC pre-fills a dither pattern in stencil bits 0–5 once per frame and compares. | ODST engine + shader |
| 4 | VISR is a post-process in the HUD stage: stencil cleared to 254, objects re-drawn with a class value, edge detection on scene depth. Structure and instanced geometry write nothing and read as class 4 ("everything else"). | ODST only |
| 5 | Camera effects take a fifth source (the `vision_mode` tag's `camera fx overlay`, when vision mode > 0.9) and do not apply the cluster palette's bloom overrides. No SSAO, colour grading or light shafts. | both ways |
| 6 | `render_method_extern_enum` is renumbered from index 19 (ODST has no `change color quinary`); `scene ldr texture` is 46 in Halo 3 and 45 in ODST. ODST adds `depth constants` (49) and `camera forward` (50). | definitions |
| 7 | Atmosphere: scripted override `atmosphere_fog_override_fade` blends one setting in over time; `Raining` flag is new but feeds material effects, not drawing. | ODST only |
| 8 | Decals: `draws only in vision mode` flag gates and fades a decal system by vision-mode intensity. | ODST only |
| 9 | Screen effects gain `tron` (depth gradient overlay that also hides the first person), blurs, vision mode, `shader effect` (`shader_screen`, drawn pre-UI or post-UI). | ODST only |
| 10 | Shader source: ODST lacks Halo 3 MCC's water early depth reject, patchy-fog soft fade, SH divide guard; simple lights still apply the translucent diffuse lobe; albedo pass writes alpha 1. | shader |

Everything else checked — frame order, instance entry-point selection, instance fade maths,
sky, atmosphere accumulation and constants, exposure maths, water stage, cluster cubemap
index, decal pass state, zone-set structures — matches Halo 3.

## 2. Definition diff (level-related groups)

### 2.1 Groups that exist in one kit only

| Group | Tag | Kit | Bearing on level drawing |
|---|---|---|---|
| `vision_mode` | `vmdx` | ODST | VISR settings: ping, 5 colour classes, mask bitmap, camera fx overlay (§5.1) |
| `scenario_pda` | `spda` | ODST | PDA map definitions: render models, colours, height map (§5.2) |
| `shader_screen` | `rmss` | ODST | Full-screen shader layer, `render layer` pre-UI/post-UI, flag `resolve screen` (§5.4) |
| `shader_black` | `rmbk` | ODST | Render method with only a material name; `tags\rasterizer\black.shader_black` `[tag]` |
| `device_arg_device` | `argd` | ODST | New object type, inserted at object type index 4 |
| `achievements`, `ai_globals`, `formation`, `game_progression`, `particle_emitter_custom_points`, `simulation_interpolation`, `squad_template`, `survival_mode_globals`, `user_interface_fourth_wall_timing_definition`, `wave_template` | | ODST | None for world drawing |
| `mouse_cursor_definition`, `render_skins_object_globals` | | Halo 3 | None |

### 2.2 Groups in both kits

"H3" = Halo 3 MCC value, "ODST" = ODST MCC value. All `[def]`.

| Group | Change | Implication |
|---|---|---|
| `scenario_structure_bsp` | Root struct 928 → 916 bytes: ODST has no `structure surfaces*` block (`structure_surface_small_block`); instanced geometry definition 196 → 184 (`surfaces*` uses `structure_surface_block`, no `large surfaces*`). | Collision surface data only; layout differs, read by definition not by offset. |
| | `instanced_geometry_flags`: H3 has bit 5 `not for render`; ODST stops at `decal spacing`. | Halo 3-only skip rule. |
| | `object_type_enum_definition`: ODST inserts `arg_device` at 4. | Every object type ≥ 4 is +1 in ODST. |
| | `object_location_placement_flags`: ODST adds bit 9 `render as default in vision mode`. | Object-side VISR. |
| | `scenario_structure_bsp_reference_flags_definition`: H3 adds bit 12 `lightmaps enable importance scaling`. | Tool only. |
| | `environment_object_refs` max 4000 → 8192; pvs-bound object blocks 6336 → 6368; acoustics environment gains `type` (outside/inside). | None for drawing. |
| | Cluster (280 bytes), instance (120 bytes), camera fx palette (48), atmosphere palette (8), cluster cubemap: identical. | Same readers. |
| `scenario` | Root 1920 → 2044. New: `campaign type` enum (`unknown, hub, linear, scene, cinematic`), `pda definitions reference` (`spda`) + inline `pda definitions`, `arg devices` + palette, `squad patrols`, `tchou shader effect HACK` and `saved film tchou shader effect HACK` (`effe`), `vision mode override` (`vmdx`), `effect GPU data!`. | See §5. |
| | `structure bsps` (108), `zone sets` (40), `zone set pvs`, `lighting zone sets`, `skies`, `cubemaps`, `decals` element: identical. No child-scenario or layer field in either root (all root field names listed and searched for `child`, `layer`). | Zone-set and sky readers shared. |
| | `scenario_zone_set_switch_trigger_volume_block` 8 → 12: adds `prepare game progression level` (string id). Trigger volumes gain `type` (`bounding box`, `sector`) with sector points. | Streaming hint, not drawing. |
| | `scenario_designer_zone_block` 188 → 200: adds `arg_device` list. | Designer zones otherwise same. |
| `scenario_lightmap`, `scenario_lightmap_bsp_data` | Structs identical. Only the shared enums above differ. Both kits have `per-pixel lightmap BSPs` and `per-vertex lightmap BSPs`. | Same tag form; the engine use differs (§4.3). |
| `sky_atm_parameters` | `atmosphere_flags` adds bit 3 `Raining`. | Not drawing (§4.5). |
| `camera_fx_settings` | 368 → 228 bytes: ODST has no `ssao`, `color grading`, `lightshafts` structs. | Halo 3 MCC-only stages. |
| `structure_design` | 64 → 68: adds `pda z-plane min:meters` at field 1. | PDA; consumer not found (§7). |
| `decal_system` | `decal_system_flags` adds bit 9 `draws only in vision mode`. | §4.9. |
| `light` | `light_definition_flags` adds bit 10 `only affects objects (shadow/gel light only)`. | Structure must skip such lights; reader not located (§7). |
| `lens_flare` | H3 MCC reworked: reflection 48 → 156 bytes (bitmap override, curves, many flags). ODST keeps the old form. | Use each kit's layout. |
| `render_method` (and every shader group that embeds it) | Parameter block: H3 has `bitmap comparison function`, ODST has `bitmap sharpen mode` at a different position. Postprocess texture 28 → 24 (H3 `comparison function`). Field 6: H3 `runtime flags!`, ODST `version!`. | Read by name. |
| `render_method_definition` | `entry_point_enum` adds 18 `stipple`; dependencies block max 18 → 19. | §4.2. |
| `render_method_template`, `pixel_shader`, `vertex_shader` | `entry_points_flags` adds bit 18 `stipple`. | Templates carry a stipple pass. |
| `render_method_option` | `render_method_extern_enum`: ODST drops 19 `change color quinary`, so `emblem color background` … `tree animation timer` are one lower (19–48 in ODST, 20–49 in H3); ODST adds 49 `depth constants`, 50 `camera forward`. Filter modes 8/9: H3 `comparison point/bilinear`, ODST `anisotropic (8)/(16)`. ODST parameter gains `suggested real min/max`, `ticks from min to max` (76 → 84). | **Resolve externs and filter modes by name.** |
| `global_pixel_shader`, `global_vertex_shader` | Entry-point block max 36 → 38; H3 element has `custom compiled shader index` (20 vs 16 bytes). | Layout only. |
| `rasterizer_globals` | Adds `Vision Mode Settings` (`vmdx`); motion blur fields changed; explicit shaders max 102 → 107. `default bitmaps[9]` is `dither_pattern2` in both `[tag]`. | §5.1, §4.2. |
| `performance_throttles` | ODST inserts flag 4 `disable patchy fog`; H3 has 6 `disable heavy perf effects (xbox)`, 7 `multithreaded visibility`. | Flag numbering differs. |
| `render_water_ripple` | 76 → 80: adds `max visibility distance`. | Ripples only. |
| `chocolate_mountain_new` | Per-object-type block max 14 → 15 (the new object type). | |
| `area_screen_effect` | Element 132 → 232: adds `delay`, `object falloff`, `tron`, `motion suck`, `horizontal blur`, `vertical blur`, `vision mode`, `vision noise`, `hud fade`, `fov in/out`, `screen shake`, `shader effect` (`rmss`). Flags renumbered (`unattached` inserted at 2). | §5.3, §5.4. |
| `scenario_*_resource` (decals, decorators, lights, cluster data, sky references, …) | Mirror the shared struct/enum changes above; `scenario_decals_block` gains one `custom` field. | |
| `decorator_set`, `wind`, `patchy_fog`, `planar_fog`, `shader_terrain`, `shader_water` (own fields), `scenario_cubemap_resource`, `structure_seams`, `scenario_structure_lighting_info` | No semantic difference. | |

## 3. Shader-source diff (world-related)

All `[hlsl]`. Line counts are differing lines after whitespace normalisation.

| File | Status | What changed, and what it means |
|---|---|---|
| `lightmap_sampling.fx`, `atmosphere.fx`, `water.fx`, `water_registers.fx`, `water_tessellation.fx`, `global.fx`, `hlsl_vertex_types.fx`, `sh_glossy.fx`, `shadow_apply.hlsl`, `wind.fx`, `final_composite.hlsl`, `final_composite_dof.hlsl`, `exposure_downsample.hlsl`, `debug_modes.fx`, `hlsl_constant_mapping.fx` | identical | Lightmap decode, scattering and water vertex path are byte-equal. |
| `entry_points.fx` | 1151 lines | Mostly restructuring: Halo 3 MCC returns `*_vsout` structs and threads `misc` (misc-attribute animation) and a third texcoord component (soft fade); ODST uses out-parameters. Semantic deltas: (a) ODST `#include "stipple.fx"` and adds `stipple_vs`/`stipple_ps` (`stipple_test`, then `calc_alpha_test_ps`, returns 0); (b) `albedo_ps` writes `albedo.w = 1` in ODST, `output_alpha` in Halo 3; (c) `calc_self_illumination_ps` takes three more arguments in ODST (`fragment_position`, `fragment_to_camera_world`, `view_dot_normal`); (d) ODST `static_per_pixel_ps` takes the lightmap texcoord as `TEXCOORD6_centroid`; (e) Halo 3 only: `apply_soft_fade`, `misc_attr_animation`. |
| `stipple.fx` | ODST only | `stipple = stipple_texture.Load(xy & 7).r; clip(stipple_threshold - stipple);` |
| `hlsl_constant_persist.fx` | 21 | ODST adds cbuffer `StipplePS { float stipple_threshold }` and `stipple_texture` at slot 19; `LDR_gamma2`/`HDR_gamma2` are `#define … false`. Halo 3 has `vs_total_time`, `ps_total_time`, `p_shader_pc_specular_enabled`, `p_shader_pc_albedo_lighting`, and the gamma2 booleans as constants. |
| `terrain.fx` | 32 | ODST adds a `stipple` entry point (no alpha test); the PC albedo debug lighting block is compiled for DX9 only in ODST, for any PC in Halo 3. |
| `water_shading.fx` | 51 | Halo 3 MCC rejects early when scene depth is nearer than the water pixel (returns the scene colour) and substitutes depth 0 when the camera is under water (`k_is_camera_underwater`). ODST has neither: it reads depth only inside the refraction branch. |
| `patchy_fog.hlsl` | 16 | Halo 3 MCC fades inscatter by `smoothstep(0.03, 0.3, scene_depth - fog_depth)`; ODST does not. |
| `final_composite_base.hlsl` + registers | 74 + 37 | Halo 3: two 3D colour-grading LUTs (`color_grading0/1`, `cg_blend_factor`) and `bloom_sampler_xform`. ODST: no grading; bloom sampled at the screen coordinate; a shield overlay (`shield_sampler`, slot 7, `CALC_SHIELD_OVERLAY`) and a stubbed health overlay. |
| `spherical_harmonics.fx` | 4 | Halo 3 guards `ambientness` against a zero numerator; ODST divides directly. |
| `simple_lights.fx` | 4 | Falloff clamp `max(0.0001, …)` in Halo 3, `max(0, …)` in ODST. ODST multiplies diffuse by `calc_diffuse_translucent_lobe`; Halo 3 MCC has that factor commented out. |
| `render_target.fx` | 2 | ODST wraps the HDR output in `#ifndef LDR_ONLY`. |
| `decorators.hlsl`, `lightmap_sampling_old.fx` | 4, 5 | Preprocessor conditions and an include guard only. |
| `hud_camera_nightvision*.hlsl`, `hud_camera_pda*`, `hud_camera_mask*`, `screen*`, `black*` | ODST only | VISR, PDA, screen-shader and black render methods. |
| `ssao*`, `lightshafts*`, `common.fx`, `misc_attr_animation.fx`, `car_paint.fx`, `zonly.fx`, `copy_depth.hlsl`, `fidelityfx_super_resolution_registers.fx`, `beam_profile_state.fx`, `particle_render.hlsl`, `screen.hlsl` | Halo 3 only | MCC-era Halo 3 additions. |

Differing files not reviewed line by line (material-side, shared with the object path the
previewer already translates per kit): `albedo.fx` (329), `bump_mapping.fx` (72),
`cook_torrance.fx` (1276), `environment_mapping.fx` (78), `self_illumination.fx` (181),
`foliage.fx` (401), `shadow_generate.fx` (205), `deform.fx` (163), `terrain_new.fx` (442),
`two_lobe_phong.fx` (205), `utilities.fx` (32, ODST adds `safe_normalize` overloads). Many of the
263 ODST-only names are un-suffixed twins of `_fx`/`_hlsl` files (`terrain` beside
`terrain_fx`) `[inferred: legacy names; the sources include the suffixed ones]`.

## 4. Topic by topic

### 4.1 Frame order for a world view

ODST `c_player_view::render` is `0x140936930`; baseline is Ares
`render/views/render_player_view.cpp:1386`. Stage order is the same; the rows below are the
only deviations `[read]`.

| Step | Halo 3 (Ares) | ODST |
|---|---|---|
| Entry | — | `rasterizer_stipple_set_fade_pass_enabled(true)` (`0x140999F10`, sets `byte_1441556A0`). |
| Screen effect sample | After chud turbulence (:1427) | First, before the suppress-scene test; has a second output used by the screen-shader stages. |
| Cluster weights | `compute_cluster_weights` (:1402) | Same call (`0x140654580`), plus scripted override (§4.5). |
| After chud turbulence | — | `tron > 0` sets `render_debug_depth_render = -2` and its scale; `hud fade` stored for the chud. |
| Camera fx | `setup_camera_fx_parameters(boost)` (:1428) | `setup_camera_fx_parameters(boost, vision_mode > 0.9)` (`0x14093A8F0`). |
| Stipple init | Clears stencil and writes the dither pattern into stencil bits 0–5 with six full-screen passes (`rasterizer/rasterizer_stipple.cpp:67`) | `0x140999F70` only binds `rasterizer_globals` default bitmap 9 to sampler 19. |
| `render_albedo` | decorators → first-person albedo → objects → structure → sky → object decals → structure decals (post-albedo pass) → z-camera (:1251) | Same order (`0x140938050`). No motion-blur blend mode around decorators. |
| After albedo | `c_screen_postprocess::render_ssao` (:1451) | No call. |
| `render_static_lighting` | opaque effects → objects → structure → sky → depth debug → decals post-static-lighting (:1142) | Same (`0x140938CE0`); the depth-debug branch doubles as the `tron` overlay (§5.3). |
| After static lighting | — | `rasterizer_stipple_set_fade_pass_enabled(false)`. |
| Dynamic lights, lightmap shadows | :1475 | Same order. |
| First person | Skipped when `render_debug_depth_render != 0` | Same test, so skipped while `tron` is active. |
| Water | :1509 | Same (`water_render` section): resolve LDR, read-only depth, submit `scene ldr texture` and `z target`, underwater fog, tessellation, shading. |
| Patchy fog queue | `if (patchy_fog_enabled)` (:1513) | Also requires performance-throttle flag `0x10` (`disable patchy fog`) clear. Sort point = camera + forward × `Transparent sort distance`; layer defaults to `normal` — same. |
| `render_transparents` | :726 | Same (`0x140939B30`): sky transparents → misc → transparent effects → sorted transparents. |
| Lens flares | :1529 | Preceded by `0x140989190`, a per-window loop over up to 256 cached entries that reads results back from the device context `[inferred: occlusion-query readback]`. |
| Postprocess | `postprocess_player_view` (:1560) | Preceded by a screen-shader call (`0x14096C880`), body not read. |
| HUD stage | chud → fade → UI → … | **`vision_mode_render` → `hud_camera` view → screen shaders pre-UI → UI → chud → fade → full-screen blur (if set) → … → screen shaders post-UI.** |

### 4.2 Structure entry points, and instance fade

Pass-level `[read]`: `c_structure_renderer::render_albedo` (`0x14093EF80`) draws
`render_cluster_parts(albedo = 1, lit|shadow mask)`; `render_static_lighting` (`0x140940B50`)
draws `static_per_pixel` (3), or `lightmap_debug_mode` (13) when the debug mode is set. Both sort
cluster parts first and draw instances before clusters. Same as Ares
`render/render_structure.cpp:628`, `:876`, `:1001`.

**Clusters** — `render_cluster_mesh_part` `0x14093F080` against Ares `:1038` `[read]`:

| Condition (entry is `static_per_pixel`) | Halo 3 | ODST |
|---|---|---|
| No lightmap for the BSP, or forced default lighting, or material group is `rmfl` (foliage) | `static_sh` + `setup_default_lighting` | Same |
| Lightmap's `clusters[cluster].pervertex block index` ≠ −1, that block's `light probe vertex buffer index` ≠ −1, and the runtime vertex buffer exists | — (no such test) | **Bind that buffer as a vertex stream and use `static_per_vertex` (4)** |
| Otherwise | `static_per_pixel` | `static_per_pixel` |

Water parts (`part flags & 8`) are skipped here in both; breakable-surface handling and the
`render_method_submit_data` argument list (12 arguments, same order) are the same.

**Instances** — `select_instance_entry_point` `0x140940F00` against Ares `:1091` `[read]`. Same
decision tree, same order:

1. No lightmap / forced default / null lightmap data → `static_sh`, default lighting.
2. `instances[i].pervertex block index` ≠ −1: if the block's vertex buffer index is −1 the entry
   stays `static_per_pixel`; else bind the lightmap's runtime vertex buffer → `static_per_vertex`
   (4); if the buffer is missing → `static_sh`, default lighting.
3. Else `probe block index` in range → decode the half-float probe, set SH constants and dominant
   light → `static_sh` (5), or `static_prt_quadratic` (8) when `lightmapping policy == single-probe`
   and the mesh has a PRT vertex buffer.
4. Else `lightmap texcoord block index` in range with a vertex buffer → bind per-instance
   lightmap UVs, stay `static_per_pixel`.
5. Else `static_sh`, default lighting.
6. Foliage that ended at `static_per_pixel` also gets default lighting.

One ODST addition: the function also runs for `lightmap_debug_mode` (13) when a global is ≤ 2
`[inferred: that global is the lightmap debug mode]`.

**Instance fade** — `render_instance_mesh_part` `0x1409403D0` against Ares `:1195` `[read]`:

| | Halo 3 MCC | ODST MCC |
|---|---|---|
| Frame setup | Stencil bits 0–5 pre-filled with an 8×8 dither by full-screen passes | Nothing; dither texture bound at slot 19 |
| Per faded part | `set_stencil_mode_with_value(object_rendering, flags + (alpha >> 3))` | If `alpha != 255` and the fade pass is enabled: colour writes off, `stipple_threshold = (alpha >> 3) / 255`, stencil mode 21, draw the part with entry point **18 `stipple`**, restore colour writes. Then stencil mode 22 with value `flags`. |
| Unfaded part | same call | Stencil mode 23 with value `flags` |
| Flags value | `0x20` decal occlusion, `0x40` heat, `0x80` first person (`rasterizer_stipple.cpp:140`) | Same three bits (`0x14099A020`); structure passes 0 for all three |

ODST stencil modes, decoded from `c_rasterizer::set_stencil_mode` (`0x14090E330`) and
`set_stencil_mode_with_value` (`0x14090E600`) `[read]`:

| Mode | Name (from the assert string) | Func | Pass op | Ref | Read mask | Write mask |
|---|---|---|---|---|---|---|
| 21 | stipple pre-pass | ALWAYS | REPLACE | 1 | 0x00 | 0x01 |
| 22 | `_stencil_mode_object_rendering_stipple` | NOTEQUAL | REPLACE | value | 0x01 | 0xE1 |
| 23 | `_stencil_mode_object_rendering_no_stipple` | ALWAYS | REPLACE | value | 0x00 | 0xE0 |
| 17 | `_stencil_mode_object_rendering` (VISR/PDA object classes) | ALWAYS | REPLACE | value | 0xFF | 0xFF |
| 10 | decals | NOTEQUAL | KEEP | 0x20 | 0x20 | 0x00 |
| 14 / 15 / 16 | `hud_camera_write` / `glass_decals_write` / `glass_decals_read` | | | | | |

The fade pass is enabled only from the start of the view until static lighting ends, so the
stipple pre-pass runs in the albedo and static-lighting passes. For a previewer the visible
result is: a faded instance pixel is kept where `dither_pattern2[x & 7, y & 7].r <= (alpha >> 3) / 255`
`[inferred from the shader and constant; the Halo 3 pattern comes from a different shader and was not compared]`.

### 4.3 Lightmap selection, layout and decode

**Selection** `[read]` — Halo 3 (`scenario/scenario_geometry.cpp:46`) has one validity test and
one lookup. ODST adds a lightmap kind:

- `scenario_structure_bsp_get_lightmap_type` `0x14051DB40` returns 0 (per-pixel), 1 (per-vertex)
  or 2 (none).
  - Per-pixel is valid when the `Lbsp` found in `per-pixel lightmap BSPs` has a matching
    `structure BSP import checksum`, the same mesh count as the BSP's render geometry, and both
    `lightprobe texture reference` and `dominant light intensity texture reference` set — the
    Halo 3 test.
  - If per-pixel is invalid, or the script toggle `byte_14345A1A0` is set, per-vertex is tried
    (`0x14051DD10`, kind 1): the `Lbsp` from `per-vertex lightmap BSPs` must match checksum and
    mesh count, at least one cluster whose mesh has parts must exist, and every such cluster must
    have a `pervertex block index`.
  - `scenario_structure_bsp_load` (`0x1402F8F90`) logs "lightmaps for bsp '%s' will be
    per-vertex" for kind 1 and "will not be available" for kind 2.
- `scenario_lightmap_find_bsp(lightmap, bsp, kind)` `0x140598E10` walks the block for that kind
  and matches on the `Lbsp`'s own `bsp reference index`, not on the block position.
- `c_structure_renderer::reset_bsp_cached_data` `0x140940DE0` stores, per BSP (16 maximum), the
  kind, the `Lbsp` and the render geometry. Render geometry is the `Lbsp`'s `imported geometry`
  when a lightmap of either kind is valid, else the BSP's own (`0x14051DC10`) — the Halo 3 rule.
- Two HaloScript handlers (`0x140816460`, `0x140816990`) request a rebuild of that cache at the
  next static-lighting pass, the first with the force-per-vertex toggle set. Their script names
  were not recovered.

**Layout and decode** — same as Halo 3:

- `lightmap_sampling.fx` is identical in both kits `[hlsl]`.
- Lightmap bitmaps have the same form in both kits `[tag]`: light-probe array 1024×1024, depth 8,
  DXT5, linear curve, no mips; intensity array 1024×1024, depth 2, DXT5 (ODST `h100_000`,
  `sc110_000`; Halo 3 `010_jungle` `010_bsp_000`). Sizes follow the BSP reference `size class`.
- `Lbsp` structs are identical `[def]`: cluster entry `{lightprobe texture array index, pervertex
  block index}`, instance entry `{texture array index, pervertex block index, probe block index}`.
- Per-vertex data has the same form: `bsp per-vertex data[]` = `lightprobe data[]` (32-byte mini
  probes) + `light probe vertex buffer index` into the `Lbsp`'s imported geometry `[def][tag]`.
  The ODST-only part is that **clusters** may point at such a block.
- The body of `render_method_submit_data` (`0x1409480A0`), which binds the array slice, was not
  read (§7).

### 4.4 Sky

Same as Halo 3 `[read]`: `c_object_renderer::submit_and_render_sky` `0x140979120` against Ares
`render/render_objects.cpp:331` (push markers, `expand_sky_object`, submit visibility, then
albedo / static lighting / transparents by pass), and `expand_sky_object` `0x140830FA0` against
`visibility/visibility_collection_objects.cpp:240` (first visible sky, origin, opaque LOD
alphas). The sky is a scenery object, so the object path applies. `scenario_sky_reference_block`
and the BSP reference `default sky` are identical `[def]`. The visible-sky list builder was not
read.

### 4.5 Atmosphere and patchy fog

| Item | Result |
|---|---|
| Cluster search | Same: radius `max(20, search radius × 3)`, 100 clusters (`0x140654580`; constants `0x141488D1C` = 20.0, `0x141488CD4` = 3.0) `[read]` |
| Cluster weight | Same: 1 when `search radius <= falloff start`, else `clamp((radius − d)/(radius − start), 0, 1) ^ power` (Ares `sky_atm/atmosphere.cpp:1217`) `[read]` |
| Setting per cluster | Same: cluster `atmosphere index` → BSP atmosphere palette → `Atmosphere Setting Index`; −1 uses setting 0 `[read]` |
| Multiplayer shortcut, `Lock Effects To Nearest Cluster` | Same `[read]` |
| Accumulation, shader constants | Same: `0x140653CD0` against `:476`, `0x140656970` against `:765` (`× 1.442695`, `max(0.1, max fog thickness)`, `1 − hg²`), patchy-fog fields only when flag bit 2 `[read]` |
| **Scripted override** | ODST only. After the weights, a per-thread record `{setting index, start weight, target weight, start tick, end tick}` is applied: `w` = smoothstep between the two weights over the tick range; every setting's weight and effect weight is scaled by `1 − w` and `w` is added to the named setting. HaloScript: `atmosphere_fog_override_fade <index> <percentage> <seconds>`. Not in Ares (string search over the whole source tree: no hit) `[read]` |
| `Raining` flag | Read only by `0x140EAA0E0`, which swaps a global material type for its alternate when the cluster's atmosphere has the flag; callers are in object material-effect code. Not used for drawing `[read]`; h100's fog bitmap is `patchy_fog_rainy` `[tag]` |
| Patchy fog | Queue rule in §4.1. Shader lacks Halo 3 MCC's soft fade (§3). `patchy_fog`, `planar_fog` definitions identical. The patchy-fog renderer body was not read. |

### 4.6 Camera effects

`c_camera_fx_values::update` `0x14091C830` against Ares `render/camera_fx_settings.cpp:616`
`[read]`:

| Item | Halo 3 | ODST |
|---|---|---|
| Source priority (`choose_valid_parameter`, `0x14091B950`) | script → cluster palette tag → scenario `camera effects` → globals default | script → **vision-mode `camera fx overlay`** → cluster palette tag → scenario → globals default. The overlay is passed only when the screen effect's `vision mode` > 0.9; the tag is the scenario `vision mode override`, else `rasterizer_globals` `Vision Mode Settings` (`vision_mode_get_globals`). |
| Cluster palette entry | From the camera's cluster `camera fx index` | Same |
| Palette `force exposure`, `force auto-exposure`, `override exposure bounds` | Applied unless the script parameter won | Same |
| Palette `override inherent bloom`, `override bloom intensity` | Applied (:681, :693) | **Not applied**: the fields exist in the tag `[def]` but `update` never reads them |
| SSAO, colour grading, light shafts | Chosen and stored (:749–:786) | Absent |
| Render exposure | `2^(scripted(exposure) + g_exposure_stops + boost) × white point × 0.66943294` (`camera_fx_settings.inl:163`) | Same (written as `/ 1.4938016`) |
| Self-illum exposure, illum render scale | `(scripted(exposure) − preferred) × scale + preferred`; `2^(self_illum − scripted)` | Same |
| Bloom colours | per-parameter update | Low-pass `0.05 × target + 0.95 × current` (Halo 3's update body was not compared) |

Tone curve and bloom passes (`postprocess_player_view`, `0x14095F9C0`) were not read; the
bloom/downsample shader sources differ and were not reviewed.

### 4.7 Water

Stage order and externs are the same as Halo 3 (§4.1) `[read]`. `water.fx`, registers and
tessellation are identical; `water_shading.fx` lacks Halo 3 MCC's early depth reject and
underwater depth substitute (§3) `[hlsl]`. `shader_water` has no field change `[def]`.
`render_water_ripple` gains `max visibility distance`. The water renderer bodies
(underwater fog, tessellation, shading, ripple update) were not read.

### 4.8 Cubemaps

Cluster cubemap index: same — first `cluster cubemaps` element's `cubemap bitmap index`
(`0x140993DC0` against Ares `cubemaps/cubemap_sample.cpp:45`) `[read]`. Instances pass their own
`cubemap 0 bitmap index` with cluster index 0 of their BSP — same as Ares
`render_structure.cpp:1236` `[read]`. Scenario `cubemaps` block, cluster cubemap struct and the
BSP reference `cubemap bitmap group reference` are identical `[def]`. Blending between two
cubemaps and the object-side sampler were not read.

### 4.9 Decals on structure

`c_decal_system::render_all` `0x14064EB20` against Ares `effects/decals.cpp:2632` `[read]`: same
state — decal depth mode, cull off, post-albedo pass adds the normal target as MRT 1, the other
pass masks alpha writes, stencil mode 10 (skip pixels whose `0x20` bit is set, i.e. objects).
Passes are in the same places (§4.1).

ODST only, in `c_decal::render` `0x14064E5F0` `[read]`: a system with flag `0x200`
(`draws only in vision mode`) is drawn only while the vision-mode intensity is > 0, and its fade
constant is multiplied by that intensity. The intensity is the value last stored by
`vision_mode_render`, so it lags one frame and is not cleared when vision mode turns off.

### 4.10 Zone sets and streaming

Structures are identical `[def]`. Engine `[read]`: lightmap and render-geometry caches are
filled only for BSPs in the active mask, 16 BSPs maximum; the per-BSP index asserts read
`MAXIMUM_STRUCTURE_BSPS_PER_SCENARIO`. Visible clusters come from the visibility region
(`collect_structure_elements_from_regions`, `0x140831E50`, same shape as Ares
`visibility/visibility_collection_structure.cpp:126`); nothing in the structure renderer draws
an inactive BSP `[inferred from the cache being mask-gated; the region builder was not read]`.

Hub data `[tag]` (`levels\atlas\h100\h100.scenario`): 11 BSPs, 25 zone sets, `campaign type = hub`.
Every zone set activates 1–3 BSPs: the shared BSP (`h100_shared`, index 8) plus one or two
district BSPs (`set_000` = 0+8, `set_000_030` = 0+1+8, `set_100_oni` = 7+8+9); `set_shaft`
is BSP 10 alone. `lighting zone sets` (10) pair each district with `extra bsp flags = 0x100`
(the shared BSP) — lightmapper input. Missions: `sc110` 8 BSPs / 8 zone sets (up to 5 BSPs
active), `l200` 9 / 12 (up to 3).

### 4.11 Instanced geometry culling and LOD

Same as Halo 3 `[read]`: `compute_instance_alpha` `0x140832710` (also inlined in `0x140831E50`)
against Ares `visibility_collection_structure.cpp:447`. Code defaults 36 / 30 pixels in both
(`0x14174D810`, `0x14174D814`); BSP reference `default instance fade start/end pixels` override
when start > end; instance `fade pixels start/end` override when start ≥ end; projected sphere
diameter × throttle `instance fade modifier` (clamped 0.001–1); `alpha = clamp((pixels − end) /
(start − end))`, or a step when start = end; instances with alpha 0 are dropped; `alpha_byte =
alpha × 255`. Visibility test, part bit-vectors and the sort by mesh are the same. ODST has no
`not for render` flag. Limits read: 512 cluster parts, 1536 instance parts.

## 5. ODST-only world features

### 5.1 VISR (vision mode) and the structure

`[read]` unless marked: `vision_mode_render`, `c_hud_camera_view::render` `0x14093D7D0`,
`vision_mode_set_shader_constants`, shader `hud_camera_nightvision.hlsl`.

| Step | Rule |
|---|---|
| When | In the HUD stage, after the scene's postprocess, if the screen effect's `vision mode` > 0. Explicit shader 91, or 94 when the caller passes mode 1 (the player view passes 0; `[inferred]` 94 is the screenshot variant, from the explicit-shader names `hud night vision` / `screenshot night vision`). |
| Settings | Scenario `vision mode override`, else `rasterizer_globals` → `globals\default_vision_mode` `[tag]`. `l200` overrides (`fx\screen_fx\vision_mode\vision_mode_l200`); `h100`, `sc110`, `sc100`, `c100` do not `[tag]`. |
| Stencil clear | The view's flags (`0x63`) select a stencil-only clear to **254**. Depth is kept. |
| Object pass | Each visible object is re-drawn against scene depth with stencil mode 17 and value `class × 63.75`. Class by type: biped, vehicle, weapon, creature, giant → by team (friend 1, enemy 2, none 0); equipment, machine, control → 0; arg device, terminal → 3; projectile, scenery, sound scenery, crate, effect scenery → not drawn (table `0x141965398`, indexed by the ODST object type). Two special cases whose detail was not recovered: a weapon is skipped when `0x140B13A70(object)` is false, and scenery or a crate gets a class when `0x140B3E550(object)` is not NONE (the assigned value is lost in the decompile). Stencil-mode changes from the normal object path are suppressed during this pass (`byte_1441556A1`). |
| **Structure, instanced geometry** | **Not drawn in this pass.** They keep the cleared 254. |
| Composite | Full-screen: mask bitmap; Laplacian of scene depth for edges (discard below 1/255); `index = (stencil + 32) >> 6`; `colors[index]` = default and ping colour of that class; distance falloff `exp2(−(d × falloff)^8)`, ping wave. |
| Class of the world | 254 → index **4**, the tag's "EVERYTHING ELSE" (`default color 4`, `ping color 4`, `alpha 4`, `intensity 4`). Structure edges come from scene depth, so they include instanced geometry and anything that wrote depth. |
| Side effects on the world | Camera fx overlay (§4.6); vision-only decals (§4.9). |

### 5.2 PDA / ARG map

The PDA does not draw the level structure `[read]`. The same `c_hud_camera_view::render`, for a
view without the vision-mode flag, draws up to four highlighted objects with stencil classes
0–3, then `c_object_renderer::render_pda_models` (`0x140977350`): every `render models` entry of
the scenario's PDA definition (`render_model` tag, `model color index`) with stencil value
`colour index × 63.75`. The composite uses `pda render model colors` (× intensity) and
`falloff radius`. h100 `[tag]`: `h100_pda.scenario_pda`, definition `l100`, 58 render models,
4 colours, height map `default_height_map`, falloff radius 150. `structure_design` `pda z-plane
min` is 1000 in `h100_design_000`; its reader was not found (§7).

### 5.3 `tron` screen effect

`[read]` When the sampled screen effect has `tron` > 0, static lighting draws the world normally,
then a full-screen pass (explicit shader 59, additive) draws scene depth through a gradient,
scaled per channel by `2^k × tron`; both first-person passes are skipped. It reuses Halo 3's
depth-render debug path (Ares `render_player_view.cpp:1184`).

### 5.4 Screen shaders, blur

`shader_screen` (`rmss`) from the screen effect's `shader effect` field is drawn at three points
(before postprocess, pre-UI, post-UI) `[read: call sites only; bodies 0x14096C880, 0x14096CA50 not read]`.
`horizontal blur` / `vertical blur` add a full-screen blur after the chud. Neither is level
geometry; both change the final picture.

### 5.5 New lighting data, flags, layers

| Question | Answer |
|---|---|
| New per-instance or per-cluster lighting data | None in the tag layout `[def]`. The new thing is the use of per-vertex blocks for clusters (§4.2, §4.3). |
| New instanced-geometry flags | None; Halo 3 has one more (`not for render`) `[def]`. |
| New sky / atmosphere fields | `Raining` flag only `[def]`. |
| Scenario layers, child scenarios | No such field in either root `[def]`. Designer zones exist in both; ODST adds the arg-device list. |
| Things in the scenario that Halo 3 lacks and that draw | PDA definitions (§5.2), `vision mode override` (§5.1). `tchou shader effect HACK`, `saved film tchou shader effect HACK` (`effe`) are `NONE` in h100; consumer not found (§7). |

## 6. Kit data check

All `[tag]`.

| Check | `h100` (hub) | `sc110` (mission) |
|---|---|---|
| BSPs / zone sets / skies | 11 / 25 / 1 | 8 / 8 / 2 |
| `new lightmaps` | `h100_faux_lightmap`: 11 per-pixel references, 11 per-vertex references | `sc110_faux_lightmap` |
| Per-pixel `Lbsp` | Present for all 11 BSPs; checksums equal the BSP's for the six compared (`000`, `090`, `100`, `shared`, `oni`, `shaft`) | Present (`000`–`030`, plus a copy of `h100_090`) |
| Lightmap bitmaps | Probe array and intensity array present for all 11 (1024² × 8 and × 2 DXT5 for `000`; smaller size classes for `100`, `oni`, `shared`) | Present, same form |
| Per-vertex buffers in per-pixel `Lbsp` | `h100_000`: 925 per-vertex blocks, used by 925 of 1775 instances; 441 instances use lightmap UVs, 393 a single probe; 0 of 68 clusters per-vertex, 67 with a texture slice | `sc110_000`: 644 blocks for 707 instances; 0 of 11 clusters per-vertex |
| Per-vertex `Lbsp` (`*_per_vertex_all`) | **Only 3 of the 11 referenced exist** (`090`, `100`, `shared`). They have no textures and per-vertex blocks for clusters (53 of 55 in `090`). All three are stale: checksums match no current BSP, and `090`/`100` carry `bsp reference index` 9 and 10 (now `oni` and `shaft`). | `h100_090_per_vertex_all` copy only |
| Cubemaps | Bitmap per BSP present except `h100_h100_shared_cubemaps` (referenced, not in the folder); 61 scenario cubemap points | Present |
| Geometry resource | `imported geometry` → `api resource` is null; vertex data is in the per-mesh raw blocks — same as the Halo 3 kit `[inferred: not compared tag by tag]` | Same |
| Atmosphere | `h100_sky.sky_atm_parameters`: 5 atmosphere settings, 6 underwater; search radius 10, falloff start 8, power 5 | — |

Consequence: with kit tags every ODST BSP resolves to its per-pixel lightmap, so the
cluster-per-vertex path (§4.2) and the per-vertex fallback (§4.3) are never taken. They matter
only if a per-pixel `Lbsp` is invalid or missing. The Halo 3 kit's `scenario_lightmap` has the
same two blocks (13 + 13 in `010_jungle`).

Tool provenance `[read, tool]`: `halo3odst_mcc_tool.exe` has commands
`faux_data_sync_per_vertex_all` and `faux_farm_begin_per_vertex_all`, and three functions
(`0x1401D50F0`, `0x1401D53B0`, `0x140227E70`) use the `_per_vertex_all` suffix.

## 7. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | How the lightmap array slice and intensity texture are bound per cluster/instance in ODST (`render_method_submit_data`, `0x1409480A0`). | Only the call sites were read (same 12 arguments as Halo 3). Decode is the same because the shader and bitmap form are identical. |
| 2 | Vertex layout of the per-vertex light-probe stream when used by a cluster. | Not read; the shader entry (`static_per_vertex_vs`) is shared with instances. Kit data never exercises it. |
| 3 | Do shipped ODST cache maps use per-vertex lightmaps for hub BSPs? | The cache builder has a report "bsp_name,is_per_pixel_lightmap,is_per_vertex_lightmap" (`0x140608C80`) and flags `generate fake small lightmaps`; not followed. Affects cache-based previews only. |
| 4 | Script names of the two lightmap-rebuild handlers (`0x140816460`, `0x140816990`). | Handler table entries found; name pointers not adjacent. |
| 5 | Whether the cluster palette bloom overrides are applied anywhere else in ODST. | Only `c_camera_fx_values::update` was read; it does not read them. |
| 6 | Reader of light flag `only affects objects`, of object flag `render as default in vision mode`, of `structure_design` `pda z-plane min`, and of the scenario `tchou shader effect HACK` references. | Not located; no string anchors beyond the field names and `object_set_vision_mode_render_default`. |
| 7 | `c_structure_renderer::render_decorators` (`0x14093F690`, 3389 bytes) against Ares `render_structure.cpp:672`. | Not compared. `decorator_set` is identical and `decorators.hlsl` differs only in preprocessor lines. |
| 8 | Water renderer, patchy-fog renderer, lights view, lightmap-shadow view, lens flares, postprocess (tone curve, bloom). | Only their call order in the view was compared. |
| 9 | Exact equivalence of the two fade dithers (Halo 3 stencil pattern shader vs ODST `dither_pattern2` threshold). | Halo 3's pattern shader was not read. |
| 10 | ODST tool-side postprocess of render methods and structure. | The tool database was used only for the provenance strings in §6. |
| 11 | Material-side shader differences (`albedo.fx`, `cook_torrance.fx`, `self_illumination.fx`, `terrain_new.fx`, …). | Listed in §3, not reviewed; the previewer translates each kit's source. |

## 8. Functions named in `atlas_tag_test.exe.i64` this round

Saved in the database. Names follow Ares, `__` for `::`.

| Address | Name |
|---|---|
| `0x140936930` | `c_player_view__render` |
| `0x140938050` / `0x140938CE0` / `0x140939B30` | `c_player_view__render_albedo` / `__render_static_lighting` / `__render_transparents` |
| `0x14093A8F0` / `0x14093AB70` | `c_player_view__setup_camera_fx_parameters` / `__setup_cinematic_clip_planes` |
| `0x140938470` / `0x140938780` / `0x14093B250` | `c_player_view__render_first_person` / `__render_first_person_albedo` / `__submit_distortions` |
| `0x14093EF80` / `0x140940B50` | `c_structure_renderer__render_albedo` / `__render_static_lighting` |
| `0x14093F4D0` / `0x14093F080` / `0x1409403D0` | `c_structure_renderer__render_cluster_parts` / `__render_cluster_mesh_part` / `__render_instance_mesh_part` |
| `0x140940F00` | `select_instance_entry_point` |
| `0x140940DE0` / `0x1409412E0` / `0x14093F690` | `c_structure_renderer__reset_bsp_cached_data` / `__submit_visibility` / `__render_decorators` |
| `0x14093ECB0` / `0x14093ED10` | `c_structure_renderer__get_lightmap_bsp_data` / `__get_render_geometry` |
| `0x140940CA0` / `0x140940CD0` | `c_structure_renderer__render_transparent_cluster_mesh_part` / `__render_transparent_instance_mesh_part` |
| `0x14051DB40` / `0x14051DD10` / `0x14051DC10` | `scenario_structure_bsp_get_lightmap_type` / `scenario_structure_bsp_has_valid_lightmap_geometry_of_type` / `scenario_structure_bsp_get_render_geometry` |
| `0x140598E10` / `0x1405986C0` | `scenario_lightmap_find_bsp` / `scenario_lightmap_bsp_get_runtime_vertex_buffer` |
| `0x1402F8F90` | `scenario_structure_bsp_load` |
| `0x140999F10` / `0x140999F70` | `rasterizer_stipple_set_fade_pass_enabled` / `rasterizer_stipple_initialize` |
| `0x140999E90` / `0x140999F20` | `rasterizer_stipple_begin_fade_pass` / `rasterizer_stipple_end_fade_pass` |
| `0x14099A020` / `0x140999F50` | `rasterizer_stipple_set_fade_byte` / `rasterizer_stipple_deactivate_fade` |
| `0x14090E330` / `0x14090E600` | `c_rasterizer__set_stencil_mode` / `c_rasterizer__set_stencil_mode_with_value` |
| `0x14064EB20` / `0x14064FB20` / `0x14064E5F0` | `c_decal_system__render_all` / `c_decal_system__submit_all` / `c_decal__render` |
| `0x14059BCB0` | `vision_mode_get_intensity` |
| `0x14093BF90` / `0x140977350` | `c_hud_camera_view__render_from_player_view` / `c_object_renderer__render_pda_models` |
| `0x140979120` / `0x140830FA0` | `c_object_renderer__submit_and_render_sky` / `c_visibility_collection__expand_sky_object` |
| `0x140831E50` / `0x140832710` | `c_visibility_collection__collect_structure_elements_from_regions` / `__compute_instance_alpha` |
| `0x140654580` / `0x140655B70` / `0x140653CD0` / `0x140656970` | `c_atmosphere_fog_interface__compute_cluster_weights` / `__populate_atmosphere_parameters` / `__accumulate_atmosphere_settings` / `__set_constant` |
| `0x1406552A0` / `0x140655400` | `c_atmosphere_fog_interface__get_atmosphere_setting` / `__get_global_atmosphere_parameters` |
| `0x14091C830` / `0x14091B950` | `c_camera_fx_values__update` / `choose_valid_parameter` |
| `0x140993DC0` | `c_dynamic_cubemap_sample__get_cluster_cubemap_index` |
| `0x140EAA0E0` | `global_material_type_apply_raining_atmosphere` (descriptive name, not from Ares) |

Names invented for ODST-only functions (no Ares counterpart): the four `rasterizer_stipple_*_fade_pass*`
helpers, `scenario_structure_bsp_get_lightmap_type`, `…_has_valid_lightmap_geometry_of_type`,
`vision_mode_get_intensity`, `c_hud_camera_view__render_from_player_view`,
`c_object_renderer__render_pda_models`.
