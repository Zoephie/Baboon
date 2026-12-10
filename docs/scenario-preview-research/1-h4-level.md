# Round 1 — Halo 4 (MCC): how the level itself is drawn

Everything that is not a placed object: frame order, structure, lightmaps,
sky, atmosphere, camera effects, water, and how a level is assembled from the
kit's loose tags. Placed objects, decorators, decals and lights are round 2;
here they appear only where the level's own drawing touches them.

## Sources and conventions

| Mark | Meaning |
| --- | --- |
| `X 0x…` | Xbox 360 debug build, `midnight_tag_debug.xex.i64` (full symbols). Used to name things. |
| `M 0x…` | MCC build, `halo4_tag_test.exe.i64` (stripped). **The behaviour that counts.** |
| `[read]` | Decompiled; the function and its address in each database checked are given. `[read X]` = 360 only, not confirmed in MCC. |
| `[tag]` | Seen in a kit tag (`~/Halo/halo4_mcc/tags`); tag and field given. |
| `[source]` | Read in the HLSL the kit's `material_shader` tags embed (extracted to scratch, 662 files, paths `data\shaders\material_shaders\…`). |
| `[inferred]` | Not read; reasoned from the above. |

- Tag-field offsets are **MCC in-memory = on-disk** offsets (blocks 12 bytes,
  tag references 16 bytes with the datum index at +12), named from
  `definitions/halo4_mcc/*.json`. The 360 build's structs are an older
  version and differ (e.g. scenario `structure bsps` is at +160 there, +164 in
  MCC); only MCC offsets are quoted unless marked X.
- MCC shader constants are set by id `(cbuffer index << 16) | vector index`
  (`sub_1408B4BA0`, M 0x1408B4BA0, asserts `buffer_index < _constantbuffer_num_internal` = 157).
  The cbuffer names come from `include\engine\engine_parameters.fxh` `[source]`;
  the pairing id ↔ name below was made by matching the vector layout and the
  360 register of the same call. Since the previewer binds by name, names are
  what matter.
- Division of labour, so the reader can weigh each part: §§1–3 (frame order,
  structure, lightmap engine side) were read first-hand. §§4, 5, 7, 8, 9 and
  10.3 were read by helper agents working in the same two databases, and the
  tag censuses and shader-source survey by others over the kit. Where their
  reads overlap mine (the lighting clear, surface numbers, entry points, the
  `Lbsp` field order, the instance order) they agree; nothing else of theirs
  was re-derived. Counts are quoted with the set they were taken over.
- MCC functions identified this round were named in the MCC database
  (`c_class__method` form); see the appendix.

## 0. What matters most

1. **Halo 4 is a deferred-light-prepass hybrid**: an albedo/normal G-buffer
   pass, then a *second geometry pass* ("static lighting") in which every
   opaque part is drawn again with a lighting entry point that reads the
   G-buffer at its own pixel and writes lit, exposure-scaled colour to one
   accumulation target. There is no separate lightmap-composite pass.
2. **The level's geometry is mostly instanced geometry, and most of it is not
   in the level's own `.scenario_structure_bsp`**: 2,676 of the kit's 2,954
   BSP files are *prefab bodies*, placed by the level BSP's
   `external references` and merged into it at load. Lightmap instance
   records index the merged list (§10, §11).
3. **With a valid lightmap the engine draws the structure from the
   `scenario_lightmap_bsp_data` tag's own render geometry** (`imported
   geometry`, Lbsp +316), not from the sbsp's (+1188) (§3.2).
4. **Which lighting entry point a part uses is decided per cluster part /
   per instance from the lightmap tag**, not from the sbsp instance's
   `lightmapping policy` (§2.4).
5. The per-pixel lightmap is three textures (a 3-slice direction array, a
   2-slice HDR colour array, an analytic/AO map) decoded in
   `include\lighting\vmf.fxh`; the sun is a baked scalar in the analytic map
   replaced inside the "floating shadow" frustum by a runtime shadow (§3).

## 1. Frame order for a world view

`c_player_view::render` — X 0x82A3A9E0, M 0x1408B63C0 `[read]`. The MCC
function inlines several 360 sub-functions; the order is the same except
where noted. Surface numbers: X = 360 `e_surface` (134 entries, names in
§1.2), M = MCC index where seen in a call.

| # | Stage | Function (X / M) | Targets | What happens |
| --- | --- | --- | --- | --- |
| 0 | Per-view setup | `compute_atmosphere_values_from_camera` X 0x82990CE8 (M inlined: `sub_140849930`, `sub_1408907E0`, `sub_140890DE0`); `screen_effect_sample` M 0x1403BDC50; `setup_camera_fx_parameters` X 0x82B704C8 / M 0x1408BA170; `setup_dynamic_light_list`; `c_water_renderer::setup_for_frame` M 0x1408A1370; `submit_frame_constants` X 0x82A7A938 / M 0x1408BA9E0; `c_atmosphere_fog_interface::submit_default_atmosphere(0)` (X `submit_atmospheric_fog_constants` 0x83AF2890, M `sub_140890BB0(…,0)`) | – | Atmosphere, screen-effect and camera-fx values for this camera; frame constants. |
| 1 | Z prepass | X `render_z_prepass` 0x83AF28C0; M inlined (`"z prepass"`) | depth only (M 7), cleared | Only when ≤ 2 player windows. Colour writes off; first-person pass 12; `c_object_renderer::render_z_prepass` (M 0x1408F75A0); `c_structure_renderer::render_z_prepass` (X 0x82BAF448 → `render_structure_z_prepass` 0x82ACF8A8; M 0x14088EAA0, gated by a debug global). A structure part is in the prepass when its material is opaque, not alpha-tested, has the render-z-prepass flag and is not no-fog (`should_render_in_z_prepass` X 0x83AB9FC8 `[read X]`); it is submitted with entry 13 `shadow_generate`, pass 12. |
| 2 | Occlusion boxes | `c_structure_renderer::render_instance_occlusion_boxes` X 0x82A98F28 / M 0x14088CE80; object and water boxes | depth | Hardware occlusion queries for instance groups, objects, water. Before albedo with ≤ 2 windows, after it otherwise. |
| 3 | Clear | `c_rasterizer_states::setup_and_clear_initial_targets` X 0x829DB330 / M 0x140858950 | depth + albedo + normal (X 9/36/38, M 7/13/14) | Colour 0 cleared to `g_game_clear_color`, normal target to the "default clear normal". |
| 4 | Camera-space cubemaps | `c_camera_space_cubemaps::udpate_cubemaps` M 0x140891E40 | – | §9. |
| 5 | "single_pass_lighting" | X `render_single_pass_lighting` 0x82B1E4C8; M inlined | same as albedo | States for pass 7. Draws things that light themselves in one pass and write packed lit colour into the albedo target under stencil: **decorators** (`c_structure_renderer::render_decorators` X 0x82A9ADF0 / M 0x1408FA170, skipped by a throttle flag 0x2000), **imposters** (`c_imposter_renderer::render(…, 7)` X 0x82B36590 / M 0x1408A2900: instance imposters with explicit shader 117 `render_instance_imposter`, vertex type 26, stencil mode 9; object imposters; `c_bbsquad_renderer`). `c_object_renderer::render_single_pass_lighting` is an empty function on 360 (X 0x83B207A0) and has no call in MCC. `c_structure_renderer::render_single_pass_lighting` (X 0x83AB9378, pass 7 over the structure) exists but is **not called** from the frame in either build. |
| 6 | Albedo | `render_albedo` X 0x82B1AC70 / M 0x1408B7900 | depth + albedo + normal | First-person pass 0; **structure** (`c_structure_renderer::render_albedo` X 0x829D9B10 / M 0x14088C230); objects (M 0x1408F5040); **sky pass 0** (`c_object_renderer::submit_and_render_sky(0)` M 0x1408F7BC0); tessellated geometry; shadowed transparents, pass 8 (M 0x1408F0440); **albedo decals** (M: `DecalManager::RenderDecals(0)` 0x14025EC50, then z-mode 1 and `c_object_renderer::render_albedo_decals` 0x1408F50D0). 360 then resolves depth/albedo (tiling); MCC has no tiling. |
| 7 | Effects bookkeeping | `EffectsMaybeAdvance`, `c_particle_system::begin_view` | – | |
| 8 | Pre-lighting | occlusion tests; `render_effects(4)` (M 0x1408B7C00); `c_render_hologram::RenderHolograms` (M 0x1408FB6B0) | | |
| 9 | Shadow mask | `render_fullscreen_shadow_buffer` X 0x829F65C8 / M 0x1408B8210 | shadow mask (X 4, M 2) + shadow maps | Object shadows (`c_lightmap_shadows_view::render`, M 0x140894F80); **floating (sun) shadows** (`render_floating_shadows` X 0x829F6CB8 / M 0x140895500) focused on the player/camera by director perspective, only when a throttle value (+64) is > 0. If nothing wrote the mask MCC clears it to ARGB 0xFF00FFFF (r 0, g 1, b 1; `c_rasterizer::clear` M 0x1408477B0 unpacks 0xAARRGGBB); 360 instead substitutes a default texture. Then rain occlusion map / rain particles / splash ripples when rain is enabled. |
| 10 | Fog volumes | `RenderFogVolumes` X 0x82968480 / M 0x1408B5310 | volume fog buffers | Skipped when holograms drew. §5. |
| 11 | **Static lighting** | `render_static_lighting` X 0x82B25E98 / M 0x1408B8930 | depth + accumulation (X 9/35, M 7/12) | Clear (below); `setup_targets_static_lighting` (X 0x82B02E38 / M 0x140858EB0) sets targets and exposure constants; z-mode 1, cull 2. Order: **objects** (M 0x1408F7040), **structure** (`c_structure_renderer::render_static_lighting` X 0x82B699B0 / M 0x14088DA20), **sky pass 1**, tessellated. |
| 12 | Single-pass composite | `apply_lightmap_shadows_to_single_pass` X 0x82B06C30 / M 0x1408B55C0 | accumulation | Fullscreen quad, explicit shader 144 `shadow_single_pass_apply`, stencil mode 25: unpacks the RGBk colour the single-pass things left in the albedo target, multiplies by the shadow mask and exposure (`shadow = saturate(m.b*m.r + m.g*(1-m.r) + 0.5)` `[source]`). 360 first builds hi-stencil (`generate_single_pass_hi_stencil` X 0x829D6D30); MCC has no such call. |
| 13 | Lit extras | first-person static lighting; shadowed transparents pass 7; `RenderScreenspaceLights` X 0x829E62C0 / M 0x1408DECA0; `render_effects(0)`; `render_screen_shaders` stage 2 (M 0x14077F4E0) | accumulation | Dynamic lights are screen-space passes over the G-buffer after static lighting. |
| 14 | Post-lighting decals, water | `DecalManager::RenderDecals(1)`; `c_water_renderer::animate_water_ripples`; `c_water_renderer::render_water` M 0x1408A0010; `render_cloth` | accumulation | Water is drawn after opaque lighting and before fog and transparents. §8. |
| 15 | Fog | screen-space atmosphere fog (X `render_screen_space_fogs` 0x82B47990; M inlined `"screen atm fog"`: `sub_140890BB0(…,2)` then `sub_140890280`), skipped underwater; patchy fog and volume fog are *queued* as transparent elements (callbacks M 0x1408B8810, 0x1408B9250) | accumulation | §5. |
| 16 | Transparents | `render_transparents` X 0x82B15340 / M 0x1408B8DB0 | depth + accumulation | Not underwater: `submit_default_atmosphere(0)`, `enable_atmosphere(0,1)` (M `sub_14088FD80`), **sky pass 2**, misc transparents, `render_effects(1)`, then the sorted transparent list (`c_transparency_renderer::sort` / `render`, M `sub_1408F2020` / `sub_1408F18B0`), which holds transparent structure parts, patchy/volume fog and hologram apply. In a cinematic an extra flagged pass follows. |
| 17 | After transparents | cheap particles; `game_engine_render`; distortion generate + apply (`"distortion_apply_and/or_motion_blur"`); first-person lighting pass; UI static lighting (campaign); **lens flares** (X `render_lens_flares` 0x82B3BC50, M `sub_1408D1030`); `render_screen_shaders` stage 3; occlusion tests | accumulation | 360 also issues the sun occlusion query (`c_sun_visibility::GenerateOcclusionQuery`) and first-person DOF here; neither call is in the MCC function. |
| 18 | Post-processing | X `postprocess_window` 0x829ED340; M `sub_1408C0540` | → display | §7. |
| 19 | 2D | `render_2d_game_elements` M 0x1408B7670 | display | HUD. |

**Static-lighting clear** `[read]` X 0x82B25E98 / M 0x1408B8930: the current zone
set (`scenario.zone sets[i]`, 416 bytes) `flags` (+264): bit 3 `disable sky
clearing` → no clear; bit 4 `override sky clear color` → clear to `sky clear
color` (+400, real_rgb, passed through the colour-degamma helper; 360 divides
the result by 32, MCC does not); otherwise clear to ARGB 0x00010408 (r 1/255,
g 4/255, b 8/255), or to 0 when the scenario `map id` (+28) is 12000 or 12100.
A debug global forces the default.

**Passes** (`e_pass`, the number handed to `draw_visible_structure` and
`select_mesh_entry_point_for_pass`) `[read]`: 0 albedo · 1 default (decal
parts) · 2 static lighting · 3 shadow generate · 4 shadow apply · 5/6
spotlight / spotlight transparents · 7 single-pass lighting · 8 albedo for
shadowed transparents · 9 active camo · 10/11 water tessellation / shading ·
12 z prepass · 13 motion blur · 14/15 volume fog stencil / depth · 16/17
(single-probe / per-vertex single pass) · 20 single pass shadowed no fog ·
21 single pass as decal.

### 1.1 What "single pass" means

`[read]` `part_is_renderable_for_pass` (X 0x82BC8920 / M 0x1408CC550): a part
whose material `IsSinglePass` is renderable **only in pass 0**. `[source]` such
materials (`FORCE_SINGLE_PASS`, e.g. `srf_foliage_vertex`) compile no static or
single-pass technique and their `albedo` entry writes `PackRGBk(lit)` to target
0 (`k = floor(maxcomp(c)*8+1)/8; float4(c/k, k/31.875)`). Stage 12 then moves
that colour into the accumulation target. Decorators and imposters use the
same route from stage 5. Not read: which stencil state marks those pixels for
single-pass *materials* in the albedo pass (stage 5 sets stencil mode 9
explicitly for imposters).

### 1.2 Render targets

`[read]` MCC table `g_surface_group_descriptions` M 0x1424A6000: 103 entries
of 0x58 bytes (index, name, flags, depth flag, size, DXGI format, sRGB flag,
alias group), created by `c_render_surfaces_interface::initialize_surfaces`
(X 0x83A61468, 134 surfaces; M 0x1408C1E90 → `sub_1408C1980`). Flag 1 = size
is the render size divided by the size fields (render size default
1920×1080); flag 8 = two format specialisations (0 → `R16G16B16A16_FLOAT`,
1 → `R11G11B10_FLOAT`). No multisampled surface exists in the MCC table.

| M idx | Name | Format | Size | Holds / written by |
| --- | --- | --- | --- | --- |
| 1 | `display` | R8G8B8A8_UNORM | 1/1 | final composite or FXAA output |
| 2 | `shadow_mask` | R10G10B10A2_UNORM | 1/1 | stage 9; r = floating sun shadow, g = object shadow (knocks out direct light), b = multiplier on the analytic scalar `[source]` |
| 3–6 | `shadow_0..3` | D24_UNORM_S8_UINT | 800², 512², 256², 128² | shadow maps |
| 7 | `depth_stencil` | D32_FLOAT_S8X24_UINT | 1/1 | scene depth (9 = read-only alias) |
| 12 | `accum_LDR` | **R11G11B10_FLOAT** | 1/1, double-buffered | lighting accumulation: static lighting, lights, water, fog, transparents, effects |
| 13 | `albedo` | R8G8B8A8, sRGB flag | 1/1 | G-buffer colour 0 (albedo rgb + a shader value); packed lit colour for single-pass things |
| 14 | `normal` | R10G10B10A2_UNORM | 1/1 | G-buffer colour 1 (encoded normal xy, 10-bit and 2-bit shader values) |
| 16 | `accum_LDR_temp` | R16G16B16A16_FLOAT | 1/2 | 2×2 downscale of 12 |
| 19–23, 42–44 | `aux_bloom`, `aux_star`, `aux_small`, `aux_tiny`, `aux_mini` (+ `…2` ping-pong) | R16G16B16A16_FLOAT | 1/4, 1/4, 1/4, 1/16, 1/64 | bloom chain; 42 is the final bloom |
| 25–40 | `aux_exposure_0..15` | R16G16B16A16_FLOAT | 1×1 | auto-exposure meter ring |
| 45, 46 | `aux_depth_of_field_high_rez`(`2`) | R16G16B16A16_FLOAT | 1/2 | DOF |
| 47–49 | `aux_volumetric_light_shafts_temp`, `_temp2`, final | R16G16B16A16_UNORM ×2, R8G8B8A8 | 1/2, 1/4, 1/4 | light shafts |
| 50 | `distortion` | R10G10B10A2_UNORM | 1/1 | distortion offsets |
| 54 | `atmosphere_fog_table_buffer` | R16G16B16A16_FLOAT | 256² | fog table (§5) |
| 55, 56 | `patchy_fog_buffer0/1` | R8G8B8A8 | 1/4 | patchy fog |
| 57–59 | `volume_fog`, `_small`, `_small_temp` | R16G16_FLOAT | 1/1, 1/4, 1/4 | fog volumes |
| 67, 68 | `shadow_variance`(`_horiz`) | R16G16_UNORM | 800² | variance shadow blur |
| 69 | `fxaa` | R8G8B8A8 | 1/1 | composite output when FXAA is on |

Absent from the MCC table (all 103 names checked): every `ssao*`,
`atmosphere_fog_mask*`, `mlaa_edge_buffer`, `antialias_curframe`,
`single_pass_result`, `accum_resolve_*`, all `*_ms`, and the 360's tiled /
resolve surfaces. `c_surface::get_surface_accum_LDR()` returns 35 on 360
(X 0x83A488C8) and 12 in MCC (M 0x1403DCD80); the float specialisation is
selected by the global `render_surface_LDR_mode` (= 1).

**Clears.** Stage 3 (`setup_and_clear_initial_targets` M 0x140858950): albedo
to the constant ARGB 0x001B3C8D; normal to the encoded view-space image of
world +Z (or 0xFF8080FF without a camera); depth is not cleared there (the z
prepass stage cleared it). The accumulation target is cleared by
`render_static_lighting` itself (the zone-set rule in §1), with the targets
`setup_targets_static_lighting` set just before the call.

**Exposure constants** (`setup_render_target_globals_with_exposure` X
0x82B11900 + `restore_…` 0x82A23838; M 0x140858AD0, also inlined in
0x140858EB0), `stops = render_HDR_target_stops` = 3:

| Constant | Value | 360 | MCC id |
| --- | --- | --- | --- |
| `ps_view_exposure` | `(E/8, 8, E, 1)` | PS c0, VS c230 | 0x1E0007 (`EngineViewPS` vector 7) and 0x7B0002 (a second copy; cbuffer 0x7B not matched to a source name) |
| `ps_view_self_illum_exposure` (`ps_alt_exposure`) | `(I, E·I/8, E·I, 1)` | PS c12, VS c231 | 0x1E0008 and 0x7B0003 |

`E`, `I` = the view's exposure and self-illum scale (§7). So the scene is
stored as radiance × E/8 and the composite multiplies by 8. On 360 `.w` is
the target's alpha multiplier; MCC writes 1.

## 2. Structure BSP geometry

### 2.1 Submission

`c_structure_renderer::draw_visible_structure(pass, draw_transparents, …, light_channel_mask)`
— X 0x82A97B08 / M 0x14088BAD0 `[read]`. Three loops, all over lists the
visibility step produced:

| Loop | List | Per item |
| --- | --- | --- |
| 1 | Visible **instance groups** (`visible_instance_group_iterator`); a bit per group member (the pass-12 set for the z prepass, else the normal set, minus the members that are fading) | `draw_one_io(…, fade 255)`. In passes 3, 5, 6 an instance is skipped unless its `Light Channels` (+56) intersect the mask. |
| 2 | Visible **clusters** | `render_cluster` (X 0x82A455C0 / M 0x14088C290): one mesh per cluster (`cluster.mesh index`), each part → `render_cluster_mesh_part`. |
| 3 | `"io_fade"`: per-instance fade list (6-byte records: instance, fade byte, flags, bsp) | `draw_one_io(…, fade)` with a stipple fade (`rasterizer_stipple_set_fade_byte`), for instances cross-fading with their imposter. |

`SetBspForStructureRendering(pass, bsp)` (X 0x82A721C0 / M 0x14088AFE0) runs
whenever the BSP changes within a loop: it hands the BSP's lightmap tag to the
material system (binding the lightmap textures, §3.3) and, for passes 0, 2, 7,
20, sets the per-BSP lighting constants (§3.4).

- **No batching beyond that**: one `draw_indexed` per part (or per run of
  visible subparts) per instance (`render_mesh_part_default` M 0x1408CCBA0).
  `c_structure_renderer::render_all_active_bsps` (X 0x83ABB358) has a path
  that draws *instance buckets* (`mesh.instance buckets`), but it is not on
  the frame path read here.
- **Cluster parts** draw with the identity matrix and no position
  compression; **instances** set the instance's 4×3 matrix (scale, forward,
  left, up, position at instance +0…+51) and the compression info of the
  instance definition (`render_instance_mesh_part` X 0x82AA45E0 / M 0x14088CAC0).
- The render geometry used is chosen per BSP: `sbsp +1188` (`render
  geometry`) or, with a valid lightmap, `Lbsp +316` (`imported geometry`)
  (M 0x14018EDF0, §3.2). Materials always come from `sbsp.materials` (+352,
  44-byte `global_geometry_material_block`: `render method` reference,
  lightmap fields, `breakable surface index` +41).

### 2.2 What is drawn at all

| Rule | Where |
| --- | --- |
| Instance flags (+54): inside a cinematic, skip `exclude from cinema` (0x1000); outside one, skip `cinema only` (0x800). | `draw_one_io` X 0x82AA08F0 / M 0x14088B8F0; the same test is in the visibility add (X 0x82A8FAE0) |
| A part is renderable when `specialized render` (+17) is 0 (`none`), its material is set, and `part type` (+16) ≠ 5 (lightmap-only). | `part_is_renderable` X 0x82AA0000 / M 0x1408CC4A0 |
| Per pass: pass 1 needs a decal material; pass 3 needs `part type` ≠ 3; passes 7/20 need the global single-pass switch; single-pass materials only in pass 0 (§1.1). | `part_is_renderable_for_pass` X 0x82BC8920 / M 0x1408CC550 |
| Parts flagged `is water surface` (part flags +18 bit 0) are skipped by the mesh-part path; water has its own renderer (§8). | `render_mesh_part` X 0x82A93A30 / M 0x1408CCA20 |
| An instance's material must be a `material` tag (assert `tag_get_group_tag(materialIndex) == c_material::k_groupCode`). | `render_instance_part` M 0x14088D060 |
| If the material has no compiled shader for the chosen entry point, nothing is drawn and `failed to load entry point [%d] of shader: %s` is logged. | `render_mesh_part_default` M 0x1408CCBA0 |

**Opaque vs transparent** `[read]` `render_instance_part` (X 0x82AA0290 / M
0x14088D060), `render_cluster` (X 0x82A455C0):

- Material *opaque and not no-fog* → drawn now (`render_instance_mesh_part` /
  `render_cluster_mesh_part`).
- Material *transparent* (only when the pass allows transparents: the albedo
  call passes 1, the static-lighting call 0) → not drawn; an element is added
  to the transparency renderer with the material's sort layer and sort offset.
  Sort point = the instance position, or the part's `transparent sorting
  index` entry of `part sorting position` (plane + point, transformed by the
  instance matrix). If the material's transparent-shadow policy is 1 or 2 it
  goes to the *shadowed* transparent list instead (drawn in stages 6 and 13;
  policy 1 uses the "as decal" callback).
- Material *opaque but no-fog* → added to the transparency renderer on sort
  layer 2 (so it draws after the fog pass).
- A material with shader flag 4 gets distance flags (camera inside the
  instance's bounding sphere, nearest distance) used by the transparent
  sorter.

So transparent structure surfaces are ordinary materials drawn later through
their own entry points by the transparency renderer; there is no separate
"transparent BSP" mesh.

### 2.3 Instance LOD: imposters

`[read X]` Each `structure_instance_group` has a transition distance; a group
is drawn as an **imposter** when its distance exceeds `group.f5 * scale +
group.f6`, or by an occlusion-query result (`instance_group_should_render_using_imposters`
X 0x8385C990). Imposter meshes live in the tag the sbsp references at +652
(`instance imposters`, group `iimz`), one mesh per group plus per-instance
subparts, drawn in stage 5 with explicit shader 117, vertex type 26
`structure_instance_imposter`, per-instance brightness `imposter brightness`
(+124) + 1 (`c_imposter_renderer::render_instances` X 0x82A980F8). Instances
between the two states are stipple-faded (loop 3 above). A previewer that
always draws full instances is exact for near geometry and differs only in
far LOD. `[tag]` `instance imposters` is set on 262 of 278 level BSPs.

There is no streaming of geometry "pieces" in the draw path; the kit's many
small BSP files are prefabs (§10). `scenario.zone sets[].streaming_reference_tag`
and the instance `streaming priority` field belong to resource streaming and
were not followed.

### 2.4 Which entry point a part draws with

`select_mesh_entry_point_for_pass(mesh, pass, lightmap_available, lighting_policy_flags)`
— X 0x82BCE448 = M 0x1408CE100, identical `[read]`.

| Pass | Entry point |
| --- | --- |
| 0, 8 | 1 `albedo` |
| 1 | 0 `default` |
| 3, 12 | 13 `shadow_generate` |
| 4 | 14 `shadow_apply` · 5 → 25 · 6 → 26 · 9 → 15 · 10 → 18 · 11 → 19 · 13 → 27 · 14 → 28 · 15 → 29 · 16 → 23 · 17 → 22 · 21 → 24 |
| 2, 7, 20 | the lighting rule below; then pass 7 maps per-pixel entries (2–6, 9, 10, 34, 35) → 21, per-vertex (7, 11) → 22, probe (8, 36, 37) → 23; pass 20 maps them → 31 / 32 / 33. A lightmap debug mode forces 16. |

Lighting rule (passes 2, 7, 20):

1. If `lightmap_available` ≠ 1 **or** mesh flag 0x4000 `mesh has no lightmap`
   (mesh +46): by the mesh's `lighting policy` (+51): 0 `vertex color` → **17
   `vertex_color_lighting`**; 1 `single probe` or 2 `prt ambient` → **8
   `static_probe`**.
2. Otherwise by the policy flags (`eLPF_*`):

| Flags | Entry |
| --- | --- |
| bit0 perPixel + bit2 | 36 `static_per_pixel_ao` |
| perPixel + 0x80 | 10 `static_per_pixel_object` |
| perPixel + 0x100 | 9 `static_per_pixel_forge` |
| perPixel + 0x20 | 6 `static_per_pixel_floating_shadow` |
| perPixel + 0x200 | 34 `static_per_pixel_floating_shadow_simple` |
| perPixel + 0x400 | 35 `static_per_pixel_simple` |
| perPixel + bit3 analyticLight (+ bit4 hybridRefinement) | 4 (5) |
| perPixel (+ bit4) | 2 `static_per_pixel` (3 `…_hybrid_refinement`) |
| bit1 perVertex + bit2 | 37 `static_per_vertex_ao` |
| perVertex + 0x80 | 11 `static_per_vertex_object` |
| perVertex | 7 `static_per_vertex` |
| neither | 8 `static_probe` |

`[source]` No material shader in the kit compiles entries 12, 14, 16, 17, 20
or 38–40 (tally over all 457 `material_shader` tags), so rule 1's "vertex
color" case draws nothing in the lighting pass — the pixel keeps the clear
colour. That is the level-side form of the fact already known for objects.

**Where the flags come from — cluster parts** `[read]`
`render_cluster_mesh_part` X 0x82AC83A0 / M 0x14088C6F0 (360:
`determine_cluster_lighting_attributes` 0x83ABA3E8): available = 1 when the
pass is 2/7/20, default lighting is not forced, the material is not group
`rmfl`, and the BSP has a lightmap tag; flags = **2 (perVertex) if the part
flag `per vertex lightmap part` (+18 bit 1) is set, else 1 (perPixel)**.
Cluster parts never get the analytic, refinement or floating-shadow bits, so
they draw with entry 2 or 7.

**Where the flags come from — instances** `[read]`
`update_cluster_instance_stream_and_determine_lighting_attributes` X
0x83ABA930 / M 0x14088ECB0, identical. `R` = `Lbsp.instances[instance index]`
(block +200, 36 bytes; fields §3.1), `F` = `Lbsp.flags` (+0):

1. No lightmap tag for the BSP, or default lighting forced → available 0,
   flags 0 (rule 1 above), default lighting constants.
2. `R.+2` (`pervertex block index`) == 0 → flags 2 → **`static_per_vertex`**.
3. Else if `R.+4` (`probe block index`) is a valid index into `Lbsp.probes`
   (+212, 92 bytes): the probe's SH (`sh terms` +36) and dual-VMF (`vmf terms`
   +0) are set as constants and
   - `R.+2` == 1 → flags 6 → **`static_per_vertex_ao`**;
   - else `R.+0` (`lightprobe texture array index`) == 1 → flags 5 →
     **`static_per_pixel_ao`**;
   - else flags 0x40 → **`static_probe`**.
4. Else (per-pixel): flags = 1 if `F & 0x200` (`Floating shadows enabled`) or
   `F & 0x4000` (`Disable Hybrid Refinement`) or a debug global, else 0x11
   (perPixel + hybridRefinement). Then by `R.+8` (`analytical light index`):
   - −1: if `F & 0x1000` (`Using simplified irradiance lighting`) → flags =
     (flags & ~0x10) | 0x400 → **`static_per_pixel_simple`**; otherwise
     **`static_per_pixel`** / `…_hybrid_refinement`;
   - 0xFFFF: flags |= 0x200 if `F & 0x1000` else 0x20 → **`…floating_shadow_simple`**
     / **`…floating_shadow`**;
   - any other value: flags |= 8 → **`static_per_pixel_analytic`** (`…_hybrid_refinement`).
   The lightmap UV stream is then bound from
   `render_geometry.per_instance_lightmap_texcoords[instance].vertex buffer index`
   (rg +124, 28-byte elements, index at +24). If that buffer is missing the
   instance falls back to step 1.

The sbsp instance's own `lightmapping policy` (+133: per-pixel shared,
per-vertex, single-probe, exclude, per-pixel ao, per-vertex ao) is read in the
draw path only by debug toggles (`render_instance_mesh_part`); the baked
choice is what `R` records.

### 2.5 Vertex streams and vertex types

`render_submit_vertex_streams` X 0x82A86E40 / M 0x1408AB4B0 `[read]`:

- Stream 0: `mesh.vertex buffer indices[0]` (mesh +24), declared by the
  mesh's `vertex type` (+49).
- Stream 1 (lightmap UV), only when the pass is 2, 7, 18, 19 or 20 and the
  entry is one of 2–6, 9, 10, 17, 21, 31, 34, 35, 36: `vertex buffer
  indices[2]` (mesh +28) if present, else `indices[1]` (mesh +26). For an
  instance with per-instance lightmap texcoords the per-instance buffer is
  bound instead (§2.4 step 4), and the engine breaks into the debugger
  (`Unused vertex buffer in instanced geometry. Maybe need to re-import
  structure?`) if such a mesh also has indices[1] or [2].
- Per-vertex lighting has **no stream**: the vertex shader fetches it from a
  texture by `SV_VertexID` (§3.5).

`[source]` `include\core\core_vertex_types.fxh`: `s_world_vertex { float4
position:POSITION; float2 texcoord:TEXCOORD0; float2 texcoord1:TEXCOORD5;
float3 normal:NORMAL; float4 tangent:TANGENT }` (rigid: same with `float4
normal`); the lightmap stream is `s_lightmap_per_pixel { float2
texcoord:TEXCOORD1 }`, copied raw into `output.texcoord.zw`. Position and both
UV sets are decompressed with `vs_mesh_position_compression_scale/offset` and
`vs_mesh_uv_compression_scale_offset` (`include\deform.fxh`); vertex alpha is
`position.w`. Which vertex types the kit's structure meshes actually carry is
in §3.6.

## 3. Lightmaps

### 3.1 Groups and references

| Group | Tag | Referenced from | Holds |
| --- | --- | --- | --- |
| `scenario_lightmap` | `sLdT` | `scenario.new lightmaps` (+1868) | `lightmap BSP references` (+4, 32-byte elements, reference at +0): one `Lbsp` per scenario BSP, **same index as `structure bsps`** (`s_scenario_lightmap::GetLightmapBSP` M 0x140178F70, `scenario_lightmap_find_bsp_handle` M 0x1401790A0 `[read]`). |
| `scenario_lightmap_bsp_data` | `Lbsp` | the above | Everything below. 1,072 bytes at the root. |
| `scenario_structure_lighting_info` | `stli` | `sbsp.structure lighting_info` (+52) | Generic light definitions and instances (the level's baked lights, including the sun), read at runtime for analytic lights (§3.4). |
| `authored_light_probe` | `aulp` | `scenario.structure bsps[i].authored light probe` (+104) | One float read by the structure path (aulp +132), §3.4. |

`Lbsp` root fields used by the draw path `[read]` (offsets verified by the
functions cited in this section):

| Offset | Field (definition name) | Use |
| --- | --- | --- |
| +0 | `flags` (word): 0x200 `Floating shadows enabled`, 0x1000 `Using simplified irradiance lighting`, 0x4000 `Disable Hybrid Refinement` | §2.4 |
| +4 | `Checksum from Structure BSP` | must equal `sbsp.import info checksum` (+48) |
| +20 / +24 | `perpixel compression scalar direct` / `… indirect new` | HDR scale of the two colour slices |
| +28 / +32 | `pervertex compression scalar direct` / `indirect` | same for per-vertex data |
| +36 / +48 | `floating shadow light direction` / `intensity` | the sun |
| +60 | `hybrid probe data per-pixel color` (bitm) | `ps_bsp_lightprobe_hdr_color` |
| +76 | `… per-pixel direction` | `ps_bsp_lightprobe_dir_and_bandwidth` |
| +92 | `… per-pixel analytic` | `ps_bsp_lightprobe_analytic` |
| +108 / +124 / +140 | `… overlay micro` / `overlay macro` / `refinement dxt3a` | hybrid refinement |
| +156 / +172 | `hybrid vMF probe data per-vertex 565` / `… lite 565` | `vs_bsp_lightprobe_data` / `vs_bsp_lightprobe_ao_data` |
| +188 | `clusters` (8 bytes: `lightprobe texture array index`, `pervertex block index`, `pervertex block offset`) | no reader found on the draw path read here |
| +200 | `instances` (36 bytes: +0 `lightprobe texture array index`, +2 `pervertex block index`, +4 `probe block index`, +6 `analytical light collision warning`, +7 `lightmap debug uv policy`, +8 `analytical light index`, +12 `per-vertex lightprobe texture offset`, +16 `matching flags`, +20 `mesh index`, +24 `instance world-space position`) | §2.4, §3.4, §3.5 |
| +212 | `probes` (92 bytes: +0 `vmf terms`, +32 `analytical light index`, +36 `sh terms`, +90 `analytical visibility`) | single-probe instances |
| +296 / +300 | material count / extra mesh count | validity check |
| +304 / +306 | lightmap width / height (shorts) | `ps_bsp_lightmap_compress_constant_2.z` |
| +316 | `imported geometry` (a whole `global_render_geometry_struct`) | the geometry that is drawn |

**The definitions JSON has +296…+315 in the wrong order.** It names +296
`Parameterization Method Checksum`, +300 `New AO checksum`, +304 `Material
Count`, +308 `Mesh Count`, +312/+314 `lightmap parameterization width/height`.
The engine compares the long at +296 with `sbsp.materials.count` and adds the
long at +300 to `sbsp` mesh count (M 0x140177F40), and reads the short at +304
as the texture width (M 0x1408C3710) `[read]`; `[tag]`
`levels\multi\ca_blood_crash\ca_blood_crash_bsp01.scenario_lightmap_bsp_data`
holds 79 at +296, 0 at +300 and 0x06000600 at +304 (1536 and 1536 as two
shorts — the size of its lightmap bitmaps), which only makes sense in the
engine's order; kit-wide the two shorts equal the colour bitmap's width and
height in 295 of 302 tags that have one.

### 3.2 When a BSP "has a lightmap"

`[read]` `c_structure_renderer::reset_bsp_cached_data` M 0x14088EAB0,
`scenario_structure_bsp_has_valid_lightmap_for_bsp_type` M 0x14018EF30,
`s_scenario_lightmap::GetIsLightmapBspDataTagValid` M 0x140177F40,
`GetAreLightmapBitmapsPresent` M 0x140177F20. All must hold:

1. `scenario.new lightmaps` is set and its `lightmap BSP references[bsp]` is set.
2. `Lbsp +4` == `sbsp +48`.
3. `Lbsp.imported geometry.meshes.count` (+320) == `Lbsp +300` + `sbsp.render geometry.meshes.count` (+1192).
4. `Lbsp.instances.count` (+200) == `sbsp +680` (`Instance Geometry Tag Instance Count`).
5. `Lbsp` compression-info count (+344) == the sbsp's (+1216).
6. `Lbsp +296` == `sbsp.materials.count` (+352).
7. The per-pixel colour bitmap (+60) **or** the per-vertex bitmap (+156) is set.

Counts 3–6 are taken **after the prefab merge** (§10); on failure the log says
`Default lighting due to prefab changes.` With a valid lightmap the BSP's
render geometry pointer is `Lbsp +316`; otherwise `sbsp +1188`
(M 0x14018EDF0 `[read]`).

### 3.3 Textures bound

`MaterialSubmitSetLightmapBSP` X 0x82AA4D70 → `submit_engine_texture(extern,
slot)` X 0x82A9C0A0 / M 0x1408CBBD0 `[read]`; names from
`engine_parameters.fxh` `[source]` (the MCC slot numbers equal the source's
DX11 slots, the 360 sampler numbers its `sN` registers).

| Shader name | Type | M slot (X sampler) | Bitmap |
| --- | --- | --- | --- |
| `ps_bsp_lightprobe_hdr_color` | Texture2DArray, slices 0 direct / 1 indirect | t26 (s16) | Lbsp +60 |
| `ps_bsp_lightprobe_dir_and_bandwidth` | Texture2DArray, 3 slices, 2 channels | t25 (s15) | Lbsp +76 |
| `ps_bsp_lightprobe_analytic` | 2D; `.x` analytic (sun) visibility, `.y` AO | t28 (s22) | Lbsp +92 |
| `ps_bsp_lightprobe_hybrid_overlay_micro` / `_macro` / `ps_bsp_lightprobe_hybrid_refinement` | 2D | t30 / t29 / t31 (s18 / s17 / s19) | Lbsp +108 / +124 / +140 |
| `ps_lightmap_sharpen_falloff` | 2D | t27 (s20) | `rasterizer_globals.material textures[0]` (`[tag]` named `sharpen_falloff_64`) |
| `vs_bsp_lightprobe_data` / `vs_bsp_lightprobe_ao_data` | Texture2DArray (vertex shader) | VS t0 / t1 (s23 / s24) | Lbsp +156 / +172 |
| `ps_view_albedo`, `ps_view_normal`, `ps_view_shadow_mask` | 2D, `Load` at the pixel | t22, t23, t24 | the G-buffer and shadow mask |

The six per-pixel textures are bound only if the analytic reference (+92) is
set. Bool `ps_bsp_boolean_enable_sharpened_falloff` (EngineBSPBoolPS index 4)
is a global.

### 3.4 Constants

| Constant (cbuffer) | Set by | Value |
| --- | --- | --- |
| `ps_bsp_lightmap_compress_constant_1` (EngineBSPPS v0; X c96) | `SetLightmapCompressionConstants` X 0x83B02BD0 / M 0x1408C3710 | `(D·512/511, I·512/511, −D/511, −I/511)`, `D = Lbsp+20 × global direct scale × per-BSP direct scale`, `I = Lbsp+24 × global indirect × per-BSP indirect`. The global and per-BSP scales are script-settable, default 1 `[inferred from the setter names]`; in a cinematic the globals come from the cinematic lighting. |
| `ps_bsp_lightmap_compress_constant_2` (v1; c97) | same | `(sharpening factor global, 1, width, 0.5/width)`, width = short at Lbsp +304. |
| `vs_bsp_lightmap_compress_constant` (EngineBSPVS; c32) | same | `(Lbsp+28 × direct scales, Lbsp+32 × indirect scales, 1, 1)` |
| `ps_bsp_lightmap_scale_constants` (EngineBSPPS v2; c220) | `SetPerBspLightmapConstants` X 0x83AB7268 / M 0x14088B120 | `(per-BSP analytic scale × global analytic scale, m, 0, 0)`; `m` = float at `aulp +132` when `structure bsps[bsp].authored light probe` is set, else 0.3. `[source]` `.y` is the minimum direct light left under an object shadow. |
| `ps_lighting_constants[4]` = `ps_model_vmf_lighting` (EngineModelLightingPS v8–11; c144) | `setup_structure_lighting_for_pass` X 0x82A720F0 / M 0x1408C4A10 → `s_dual_vmf_basis::SetDefaultLighting` M 0x1408E6B70 | default `{(0,0,1,0.1), (3,3,3,0), (0,0,−0.8,0.2), (1,0.9,0.9,1)}`; replaced by the probe's VMF for single-probe instances (`set_lightmap_vmf_constants` M 0x1408C3DF0). |
| `ps_model_sh_lighting[8]` (v0–7; c136) | `SetLightmapSHConstants` X 0x82A7EEB0 / M 0x1408C38F0 | the probe's SH for single-probe instances; cleared by default lighting. |
| `ps_floating_shadow_light_direction`, `_intensity`, `ps_static_floating_shadow_sharpening` (v12–14) | `c_lightmap_shadows_view::SetShaderConstantsForFloatingShadow` X 0x83A97178 / M 0x140893420 | `(dir.xyz, cascade half-width)`, `(analytic scale × intensity.rgb, cascade length)`, `(s+1, (s+1)/2 − 0.5, 0, 0)` with `s` = a global + `structure bsps[bsp].static shadow sharpening` (+184). Direction/intensity come from the per-BSP floating-shadow info built from `Lbsp +36 / +48`. The two `.w` extents are 0 when floating shadows are not running. |
| `vs_floating_shadow_inverse_frustum_transform[3]` (EngineModelVS v1–3) | same | world → cascade space, only when floating shadows run and the pass is not 7. |
| `ps_boolean_using_floating_sun`, `_using_analytic_light`, `_using_analytic_light_gobo` (EngineBSPBoolPS 0–2; X b116–118) | `SetAnalyticLightConstants` X 0x82A67560 / M 0x14088AD70, per instance | From `Lbsp.instances[i].analytical light index`: 0xFFFF → floating sun; another valid index → analytic light (+ gobo if the light has one). |
| `ps_analytic_light_position`, `_intensity`, `_gobo_rotation_matrix_0..2` (v15–19; c212–216) | same → `c_lighting_interface::GetAnalyticLightData` X 0x83B02630 / M `sub_1408C2550` | From `stli.generic light instances[index]` and its definition: position/direction vector (instance +44), colour × intensity (functions evaluated at 0; colour degamma'd for one instance type), gobo rotation from the instance axis and the definition's rotation; the gobo bitmap goes to slot 15 (`ps_dynamic_light_texture_cube`). |
| `vs_mesh_lightmap_compress_constant` (EngineMeshVS; c15) | `SetupVertexLightmapCompressData` X 0x83B03748 / M 0x1408C3B10, per instance in `draw_one_io` | `.z` = `Lbsp.instances[i].per-vertex lightprobe texture offset` (+12); `[source]` `.w` = probe analytic scalar. |
| `ps_debug_ambient_intensity` (EngineViewPS v16; c232) | `setup_default_lighting` X 0x82A72368 / M 0x1408C3E60 | `(0.2, 0.2, 0.3, 0)` when a BSP has **no** lightmap (added to diffuse, `diffuse_models.fxh` `[source]`), else 0. |

### 3.5 The decode

All `[source]`, `include\lighting\vmf.fxh` (function `sample_lightprobe_texture`
unless said), entered from `CommonPerPixelLightingPS` /
`CommonPerVertexLightingPS` in `include\entrypoints\static_lighting.fxh`.

```hlsl
tex[0..2] = ps_bsp_lightprobe_dir_and_bandwidth slices 0,1,2 (.xy)
tex[3..4] = ps_bsp_lightprobe_hdr_color slices 0,1
tex[5]    = ps_bsp_lightprobe_analytic (.x; also .y for floating-shadow and object modes)
const float baseExponent = log(1.0f / 512.0f);
float2 v = float2(exp(baseExponent * tex[3].w), exp(baseExponent * tex[4].w));
float2 hdrScalar = v.xy * ps_bsp_lightmap_compress_constant_1.xy + ps_bsp_lightmap_compress_constant_1.zw;
coefficients[0].xyz = float3(tex[2].x, tex[0].xy);  .w = sqrt(1 - dot(xyz, xyz))   // direct, linear SH
coefficients[2].xyz = float3(tex[2].y, tex[1].xy);  .w = sqrt(1 - dot(xyz, xyz))   // indirect
coefficients[1].xyz = hdrScalar.x * tex[3].rgb;     .w = tex[5].x                   // direct colour, analytic scalar
coefficients[3].xyz = hdrScalar.y * tex[4].rgb;     .w = tex[5].y or 1              // indirect colour, AO
```

- So the stored alpha `a` gives the scale `S·(512^(1−a) − 1)/511` (S = the
  compression scalar): 1 at a = 0, 0 at a = 1.
- The direction slices are used without a `*2−1` on DX11, so they must be
  signed-normalised textures (the 360 comment says `DXN [-1, 1]`).
- **Simple modes** (entries 34, 35; `sample_lightprobe_texture_simple_irradiance`):
  only colour slice 0 is read, as irradiance: `coefficients[0].xyz =
  (exp(baseExponent*irr.w) * compress_1.x + compress_1.z) * irr.xyz`.
- **Hybrid refinement** (entries 3, 5), only within 8 units of the eye and
  where the micro overlay's alpha > 0: `overlay_micro = floor(micro*255 −
  0.5)*5`, `overlay_macro = floor(macro*65535 + 0.5)*5`, texel = `overlay +
  frac(uv * compress_2.z) * 4`; the refinement texture's value ×15/14 scales
  the direct colour, faded out between 5 and 8 units. `[tag]` the three
  refinement bitmaps are unset in the sample tag inspected (§3.6), and its
  flags include `Disable Hybrid Refinement`.
- **Evaluation** (`VMFDiffuse`): `diffuse = LinearSHEvaluate(direct) *
  lerp(saturate(shadow_mask.g + ps_bsp_lightmap_scale_constants.y), 1,
  savedAnalyticScalar) + LinearSHEvaluate(indirect)`; `LinearSHEvaluate` =
  colour × `ps_lightmap_sharpen_falloff` sampled at `(dot(linearSH,
  float4(fC1·N, fC0)), geometric factor)`, `fC0 = 1/(2√π)`, `fC1 = √3/(3√π)`
  (`sh.fxh`).
- **The sun** (`apply_shadow_mask_to_vmf`, `add_analytic_light_to_light_data`
  in `floating_shadow.fxh`). `a` = the analytic scalar (`coefficients[1].w`).
  - Floating-sun modes (entries 6, 34; others when `ps_boolean_using_floating_sun`):
    `a' = lerp(shadow_mask.r, a, t)`, `t = saturate(1 + maxcomp(abs(shadowProjection) −
    (intensity.w, direction.w, direction.w)))`, forced to 0 where the baked
    value is exactly 0, then `× shadow_mask.b`. `shadowProjection` is the
    vertex position in cascade space. Light added: direction
    `−ps_floating_shadow_light_direction.xyz`, intensity `a' × AO ×
    ps_floating_shadow_light_intensity.xyz`, diffuse scalar 1/π. Entry 6 also
    sharpens the baked scalar: `saturate(a * sharpening.x − sharpening.y)`.
  - Analytic modes (4, 5): a point light at `ps_analytic_light_position`,
    intensity `a × ps_bsp_lightmap_scale_constants.x × [gobo] ×
    ps_analytic_light_intensity`.
  - Entries 2, 3, 35 add no analytic light: all lighting is in the colour slices.
  - **Consequence for a previewer**: outside the cascade (`t` = 1) the sun is
    the *baked* analytic scalar. With the two extents `.w` = 0 and a zero
    frustum transform — the state the engine itself sets when floating
    shadows are off (M 0x140893420) — `t` is 1 everywhere, so a static
    preview gets baked sun shadows without rendering any cascade. The shadow
    mask must then read (r any, g 1, b 1).
- **Per-vertex** (entries 7, 11; `sample_lightprobe_texture_565_vs`): `idx =
  SV_VertexID + (int)vs_mesh_lightmap_compress_constant.z`; texel
  `(idx % 1024, idx / 1024)` of `vs_bsp_lightprobe_data`; slices 0/1 = direct/indirect
  colour, 2–4 = `sh1..3`; `dirDirect = (sh1.r, sh2.r, sh3.r)*2−1`,
  `dirIndirect = (sh1.b, sh2.b, sh3.b)*2−1`, intensity `exp(log(1/512)*sh3.g)`
  × `vs_bsp_lightmap_compress_constant.x` (`.y` for indirect), sun = `sh2.g`,
  AO = `sh1.g`. The AO variant (entry 37) reads one texel of
  `vs_bsp_lightprobe_ao_data` (analytic, intensity ×2, AO) over the probe
  constants.
- **Probe** (entry 8): `ps_model_vmf_lighting` + `ps_model_sh_lighting`, as
  for objects.
- **Output**: `SV_Target0` only. `pixel_lighting()` (the material) multiplies
  by the albedo re-read from the G-buffer, then `ApplyExposureSelfIllum`:
  `rgba *= lerp(ps_view_exposure.xxxw, ps_view_self_illum_exposure.yyyw,
  saturate(selfIllum))`, alpha = self-illum intensity, `max(·, 0)`.
- **G-buffer** (`albedo_default_ps`, `entrypoints\albedo.fxh`): target 0 =
  `(albedo.rgb, shaderValues.y)`; target 1 = `(EncodeWorldspaceNormal(normal),
  shaderValues.x, shaderValues.z)` with `EncodeWorldspaceNormal`: `n =
  normalize(mul(n, ps_worldspace_normal_axis)); n.xy / sqrt(n.z*8+8) +
  512/1023` (`core_functions.fxh`).

### 3.6 What the kit's loose tags hold

**The lightmap data is present and decodable in the loose tags**, for campaign
and multiplayer alike. All `[tag]`; "kit-wide" = every tag of the group (422
`Lbsp`, 2,954 sbsp, 49 `sLdT`). Samples: `environments\solo\m10_crash`
(24 BSPs; `00_cryo_room` = CRYO) and `levels\multi\ca_warhouse` (WH).

**Chain** (same in both): `scenario.new lightmaps` → `sLdT.lightmap BSP
references[i]` (one per `structure bsps[i]`, not per zone set; all 49 `sLdT`
are named `*_faux_lightmap`) → `Lbsp` → bitmaps named
`<scenario>_<bsp>_dualvmf_hybrid_*`. Of the 422 `Lbsp`, 275 are level
lightmaps and 147 belong to lightmapped objects (referenced from
`render_model.lightmap bsp data reference`). `m05_prologue` and
`m95_epilogue` point at a missing `sLdT`; 1 level reference dangles; the
`wetness bsp reference` of every entry dangles (0 wetness tags in the kit).

**Bitmaps** — single image, 0 mips, linear curve, pixel data present in all
2,253 referenced bitmap files; `extract-bitmap` decoded all 8 of CRYO:

| `Lbsp` field | Type / format | CRYO | WH | Set kit-wide (level / object) |
| --- | --- | --- | --- | --- |
| per-pixel color | array ×2, dxt5 | 1280² | 1280² | 265 / 37 |
| per-pixel direction | array ×3, dxn | 1280² | 1280² | 254 / 37 |
| per-pixel analytic | 2D, dxt5a or dxn_mono_alpha | 1280² | 1280² | 265 / 147 |
| overlay micro | 2D, a8 | 1280² | – | 139 / 0 |
| overlay macro | 2D, r16g16, 1/8 size | 160² | – | 139 / 0 |
| refinement dxt3a | 2D, width 8060 | 8060×532 | – | 139 / 0 |
| per-vertex 565 | array ×5, r5g6b5, width 1024 | 1024×92 | 1024×176 | 266 / 147 |
| per-vertex lite 565 (files `…_vertex_ao_565`) | 2D, r5g6b5, width 1024 | 1024×4 | 1024×316 | 264 / 144 |
| forge per-pixel color / sun | array ×1, dxt5 / dxn | – | 1024² | 10 / 0 |

- These match the shader exactly: 2 colour slices, 3 direction slices, one
  analytic map; the refinement width 8060 is the constant in the shader
  (`overlay_width = floor(8060 / 5)`); the per-vertex texture is 1024 wide
  (`idx % 1024`), 5 slices.
- The direction bitmap is plain `dxn` with no signed flag; the shader uses
  its values raw as a signed vector, the same convention as the kit's normal
  maps (`sample_2d_normal_approx` has no `*2−1` either) — so it is created as
  a signed format `[inferred]`.
- Colour, direction, analytic and micro always share dimensions; square
  sizes 32–1792 occur. Flags decide the set: `Disable Hybrid Refinement` ⇒ no
  overlay/refinement bitmaps (270 of 270); `Using simplified irradiance
  lighting` (11 tags) ⇒ no direction bitmap and a 1-slice colour bitmap. The
  flags `compressed` and `faked lightmap tag for cache build` are set on 0 of
  422.
- Bitmap sets per level `Lbsp`: all 8 → 138; colour + direction + analytic +
  2 per-vertex → 105 (+10 with the two forge bitmaps); colour + analytic + 2
  per-vertex → 11; none → 9; old layouts → 2.
- Scalars: `perpixel compression scalar direct` / `indirect new` CRYO 132.459
  / 7.736, WH 37.785 / 86.338 (kit range 0–512); `floating shadow light
  direction` WH (0.594, 0.797, −0.110), intensity (23.12, 10.77, 5.28), both
  0 in CRYO (indoor). In `ca_warhouse_planet` the direction equals the
  negated `up` of the `stli` light instance whose definition has `sun` on.

**Records.**

- `Lbsp.clusters[]`: count = sbsp cluster count in 275 of 275 level tags, and
  1,554 of 1,555 records are (−1, −1, 0): **clusters carry no lightmap**.
  In M10 and WH all 86 cluster meshes have no parts at all — every drawn
  triangle of those levels is instanced geometry. Cluster geometry does
  exist elsewhere (e.g. the 12 water meshes of `z11_valhalla_bsp01`).
- `Lbsp.instances[]`, level tags kit-wide, by record shape — these are
  exactly the cases of the engine rule in §2.4:

| `+0` array idx, `+2` pervertex block, `+4` probe, `+12` pv offset | Count | sbsp policy | Engine result |
| --- | --- | --- | --- |
| (0, −1, −1, −1) | 93,561 | per-pixel shared | per-pixel family (step 4) |
| (−1, 0, −1, ≥0) | 54,629 | per-vertex (ao) | `static_per_vertex` (step 2) |
| (−1, 1, ≥0, ≥0) | 42,089 | per-vertex (ao) | `static_per_vertex_ao` (step 3) |
| (−1, −1, ≥0, −1) | 4,585 | single-probe | `static_probe` (step 3) |
| (−1, −1, −1, −1) | 60 | exclude | falls to step 1 (no lightmap UVs) |

- `analytical light index`: −1 in 142,858 records, 0xFFFF in 41,842
  (floating sun), 0…N in 10,294 (an `stli` light instance: every such value
  in M10 is below the BSP's light-instance count).
- Per-vertex blocks: block 0 addresses the 5-slice per-vertex bitmap, block 1
  the 1-slice "lite" (AO) bitmap, at texel `offset + vertex index`; offsets
  are contiguous by mesh vertex count and the bitmap height is
  ceil(total / 1024) rounded up to 4 in all 5 cases checked `[inferred from
  data, consistent with the shader]`.
- `Lbsp.probes[]`: one per instance with a probe index (WH: 651);
  `Lbsp.airprobes[]` (WH: 183).

**Geometry.**

- **No GPU buffers in loose tags**: `api resource` is null in all 2,954 sbsps
  and in every geometry struct of all 422 `Lbsp`. Vertices and indices are in
  `per mesh temporary[]`: `raw vertices` (104 bytes: position, texcoord,
  normal, binormal, tangent, `lightmap texcoord`, node indices/weights,
  `vertex color`, `texcoord1`) and `raw indices` (16-bit; `raw indices32`
  empty in the samples). The mesh's `vertex buffer indices` are therefore
  load-time values; the streams of §2.5 must be built from the raw data.
- Instance-definition meshes store position and texcoord normalised against
  `compression info[definition.compression index]`; cluster meshes are in
  world units.
- **The sbsp has no lightmap UVs** (`lightmap texcoord` all zero except on
  meshes flagged `mesh has authored lightmap texture coords`). **`Lbsp.imported
  geometry` is the lightmapped copy** of the level's *and its prefabs'*
  meshes: per mesh index the index count equals the sbsp's (8,774 of 8,774 in
  M10) but the vertex count differs (7,221 equal, 1,404 more, 149 fewer), so
  lightmap UVs cannot be grafted onto sbsp vertices — the `Lbsp` mesh must be
  drawn as a unit, as the engine does.
- Lightmap UVs per instance: `imported geometry.per_instance_lightmap_texcoords[instance].texture
  coordinates (concise)`, 2 floats per vertex in 0…1 atlas space, count =
  mesh vertex count on every per-pixel instance with a mesh (8,276 in M10,
  968 in WH). Instances sharing a mesh have different UV sets.
- sbsp mesh tallies (M10 / WH + planet): `vertex type` rigid 7,472 / 737,
  world 1,302 / 297 (no world mesh has vertices in these two levels); flag
  `mesh has per-instance lighting` 8,712 / 1,010; `lighting policy` is
  `vertex color` and `PRT vertex type` `No PRT` on every mesh.
- `Lbsp.shadow geometry` (the static shadow casters for floating shadows) has
  meshes in 40 level tags; `Dynamic Light Shadow Geometry` in 27.
- Stale pairs: in 11 of 275 level `Lbsp` the `Checksum from Structure BSP`
  differs from the sbsp's `import info checksum` — by §3.2 those BSPs run
  without a lightmap in this build.

### 3.7 Lighting stored for objects (list only; round 2)

`Lbsp.probes` (per-instance probes), the scenario `airprobes` block and
`structure_meta.Airprobes`, `scenario.structure bsps[i].authored light probe`
/ `vehicle authored light probe` (`aulp`), the per-BSP floating-shadow info
(sun direction/intensity) and `stli` generic lights; object entries 10/11
(`static_per_pixel_object` / `static_per_vertex_object`) for lightmapped
objects and 9 (`static_per_pixel_forge`, `ForgeLightBaker::*` X 0x83A34C48…)
for Forge pieces relit at runtime.

### 3.8 Sun shadows at runtime ("floating shadows")

`[read]` `c_lightmap_shadows_view::render_floating_shadows` X 0x829F6CB8 / M
0x140895500. Settings are per scenario BSP entry,
`structure bsps[i].floating shadow settings` (+180): `number of cascades`,
`quality` (8 / 12 / 6 tap), `resolution` (512 or 800), `static shadow
sharpening`, and 4 frustums of 24 bytes (`cascade half-width`, `cascade
length`, `cascade offset`, `bias`, `filter width`, `sun direction offset`).
The BSP under the focus point supplies the settings; the light direction is
`Lbsp +36` of a BSP whose `Lbsp.flags` has 0x200. Each cascade renders the
static shadow geometry and objects into a shadow map and is applied to the
shadow mask's red channel with a rotated-Poisson explicit shader (162 / 181 /
182 `[source]`). Cloud shadows: §4.

## 4. Sky

### 4.1 Definition and choice

| Rule | Evidence |
| --- | --- |
| `scenario.skies[]` (+220, 52 bytes): `sky` (+0, a **`.scenery`**), `cloud scale` (+16), `cloud speed` (+20), `cloud direction` (+24), `cloud texture` (+28), `name` (+44), `active on bsps` (+48) | `[read]` `GetOrCreateSkyObjectFromScenarioSkyIndex` X 0x832991A8 / M 0x140480A90 |
| The sky is an ordinary scenery object the engine creates (`create_from_sky`, type 6), cached in a 32-slot table plus one script-override slot | same |
| Skies are created at zone-set activation for each sky whose `active on bsps` intersects the active BSP mask; that mask is derived at runtime: `skies[structure bsps[b].default sky] |= 1 << b` | `[read]` X 0x84A61FD8; M 0x140E290E0, 0x140E2D180 |
| **One sky per view**: the script override object if set (`SetSkyObjectOverride`), else `scenario.structure bsps[BSP of the camera's cluster].default sky` (+70). No per-cluster sky field is read. | `[read]` `GetSkyObjectFromBspIndex` X 0x83299688 / M 0x140480CF0; `collect_objects_and_lights_from_regions` X 0x82B139C8 / M 0x140780080 |

`[tag]` 100 `skies[]` entries in the kit, 97 with a scenery; `default sky` ≥ 0
in 221 of 281 BSP entries. No cluster in any loose BSP has the `is the sky`
flag or a `sky owner cluster`, and the draw path does not ask for one.

### 4.2 How and when it draws

`c_object_renderer::submit_and_render_sky(mode, user)` X 0x82A12848 / M
0x1408F7BC0 `[read]`: the sky object (and its children) is put in the
visible-object list with the "is sky" hierarchy flags and drawn by the normal
object renderer through its materials — skies are ordinary materials
(`[tag]` mostly `srf_constant` 250, `srf_constant_vertalpha` 92,
`srf_ca_skybox*`, `srf_ca_color_warp*` on sky paths; `[source]` no sky entry
point, define or depth trick exists in the 662 source files).

| Mode | Stage | State |
| --- | --- | --- |
| 0 | albedo, after structure and objects | pass 0 (`albedo`), inheriting the albedo state — so the sky writes the G-buffer and depth `[inferred: no depth-range, far-plane or clip trick in this function]` |
| 1 | static lighting, last | z test without write, cull mode 2, `setup_default_lighting(force default or no lightmap on any active BSP)`, pass 2 |
| 2 | transparents, first | pass 7 + transparent flag, then the sorted transparent render: the sky's transparent parts (clouds, sun cards) |

- **Camera attach** `[read]` X 0x82B76EA0 / M 0x1408F47C0: if the sky's
  `model.flags` (+400) bit 5 (`If sky attaches to camera`), every sky object's
  root translation += `(camera − sky root) · (1 − p)`, `p = trunc(model.Sky
  parallax percent (+500) · 255) / 255`. `p` = 0 centres the sky on the
  camera. **No scale is applied.**
- **Lighting**: a sky object skips lightmap/probe sampling
  (`object_refresh_lighting` X 0x83ABFF68 `[read X]`); which entry point its
  opaque parts get in pass 2 follows the object rule (round 2) — not traced
  here.
- **Background** behind the sky: the accumulation clear of §1 (zone set).
- **Fog on the sky**: the screen fog pass has no mask or stencil and reads
  depth, so sky pixels are fogged by their depth, limited by each fog's `fog
  falloff end` `[inferred from §5.3]`.

### 4.3 Sun, flares, clouds

- **The sun** of a BSP is `Lbsp.floating shadow light direction` (+36) /
  `intensity` (+48), valid when `Lbsp.flags` has `Floating shadows enabled`
  (0x200). Readers `[read]`: static lighting (§3.4), the fog light (M
  0x140886F70), light shafts (M 0x1408BCC80).
- `c_sun_visibility` (X 0x83AFE7D8…) is **not a flare**: it is a per-object
  sun-occlusion query (a 256² view along the sun, static shadow geometry via
  explicit 52) whose result scales an object's sun light `[read X]`.
- **Lens flares a level adds**: `scenario.scenario attached lens flares[]`
  (+684: `cutscene flag index`, `lens flare reference`), one flare created at
  each flag whose BSP is active (`LensFlaresCreateScenarioAttachedLensFlares`
  X 0x82A706F0 `[read X]`); drawing is the object flare path (explicit 46, M
  `sub_1408D1030`).
- **Cloud shadows — 360 only.** X: enabled when `skies[0].cloud texture` is
  set; a fullscreen pass (explicit 75, multiply, blue channel of the shadow
  mask, uv = `world.xy · ps_cloud_constant.y + .zw`)
  (`ShouldRenderCloudShadows` / `RenderCloudShadowsToShadowMask` X 0x83A9E280
  / 0x83A9E388 `[read X]`). **MCC: dead** — the cloud texture global has no
  writer, no `set_explicit_shaders(75, …)` exists at the 79 call sites
  scanned (2 callers could not be decompiled, §14), no render function reads
  `skies[]` beyond the sky object, and the shader itself is a stub (§12).
  `[tag]` 1 of 454 scenarios sets a cloud texture (`levels\dlc\ca_port`).

## 5. Atmosphere and fog

### 5.1 Data and selection

- Groups: **`atmosphere_fog`** (`fogg`, 300 bytes: sky / ground / ceiling fog
  structs, fog light, patchy fog, volume fog, light shaft, weather effect)
  and **`atmosphere_globals`** (`atgf`, `scenario +1852`: patchy-fog bitmap,
  sheet settings, sort distance). The names `sky_atm_parameters` etc. from
  older games do not apply.
- Palette `scenario.atmosphere[]` (+1388 → `fogg`; `m60_art` has 32 entries);
  per-cluster index
  `sbsp.clusters[].atmosphere index` (char, cluster +25); volumes
  `scenario.atmosphere dumplings[]` (+844, palette index at +56).
- `[tag]` `atmosphere globals` in 47 roots; 212 palette references in 55
  scenarios; dumplings in 21 scenarios; 247 `fogg` tags. In loose BSPs the
  cluster `atmosphere index` is −1 in all 1,558 clusters; the authored value
  is `scenario.scenario cluster data[bsp].atmospheric properties[cluster].type`
  (set in 8 roots) (§11).

**Selection** — `c_atmosphere_fog_interface::sample_atmosphere(cluster, camera,
out)` X 0x82B78870 / M 0x1408907E0 `[read]`, once per view from the camera's
cluster (falling back to the last valid one):

1. Nothing unless the game-state "atmosphere fog enable" is on.
2. In a cinematic that names a fog tag: that tag, weight 1.
3. Otherwise `atmosphere globals` must be set and the palette non-empty.
   Palette of 1: entry 0, weight 1.
4. Else each **dumpling** with weight w > 0 adds its palette entry; if Σw < 1
   the camera cluster's entry gets 1 − Σw; if still < 1, palette 0 gets the
   rest.

Dumpling weight (M 0x14044FE10): 0 outside the cull radius, above max point z
+ `height`, below min z − `sink`, or outside the outer polygon; 1 inside the
inner polygon; else `d_outer / (d_inner + d_outer)`. **No temporal blend**:
recomputed from the camera position every frame.

Blending (`AccumFog` X 0x829721D8 / M 0x14090ABD0): per fog struct with weight
`W = w · thickness`; base height (+ camera z with the "height camera
relative" flags), fog height, falloff end and colour are W-weighted averages;
thickness = ΣW / Σw; distance bias a w-average.

Tag load (`fogg` postprocess M 0x140886870, 0x1408875A0): colour ×= `fog color
intensity`; a fog with a `Function` gets thickness = `996.58 / fog falloff
end`; a cleared enable flag zeroes its thickness; sky enabled with ground
thickness ≤ 0 swaps sky and ground; ceiling fog is dropped unless sky and
ground are both enabled and no function is used.

### 5.2 Constants

`submit_default_atmosphere(type)` (X `submit_atmospheric_fog_constants`
0x83AF2890 → `set_constants_internal` 0x83AA86E8; M 0x140890BB0) `[read]`.
It returns the fog type: −1 with neither sky nor ground; else bit 0 =
separate (not mixed), bit 1 = function tables, bit 2 = fog light.

| Constant (`EngineAtmosphere`, X c232…) | MCC id | Value |
| --- | --- | --- |
| `s_atmosphere_constant_0` | 0x8B0000 | `(maxDist, 1/maxDist, zFloor, zCeil)` |
| `_1` | 0x8B0001 | `(2^Y, coeff_b, clamp(cam.z, zFloor, zCeil), zMid)` |
| `_2` | 0x8B0002 | `(1/coeff_b, Y, 2^−Y, log2(1/coeff_b))` |
| `_3` | 0x8B0003 | `(1/(zCeil−zMid), −zMid/(zCeil−zMid), 1/(zMid−zFloor), −zFloor/(zMid−zFloor))` |
| `_4…_6` when applying (types 0, 3): fog light | 0x8B0004 ×3 | `(dir, radius_scale)`, `(colour, radius_offset)`, `(angular falloff steepness, distance falloff steepness, 1/(nearby cutoff percentage − 1), 0)` |
| `_4,_5` sky, `_6,_7` ground, `_8,_9` ceiling when generating the table (type 2) | 0x8B0004… | `(colour, thickness′)`, `(fog height, base height, fog falloff end, distance bias)` |
| `atmosphereGroundFunction[64]`, `atmosphereSkyFunction[64]` | 0x720000, 0x720040 | only with function tables |
| `s_atmosphere_fog_light_enable`, `s_atmosphere_fog_enable` (`EngineAtmosphereFlags`) | 0x8C0000 | bools |
| `vs_atmosphere_fog_table` | VS slot 2 = surface 54 | the 256² table, clamp, linear |

Formulas (`calculate_screen_fog_LUT_constants` M 0x14090B4C0 with
0x14090AA20, 0x140887370, 0x14090BA90; X 0x82B78D28):

- `thickness′ = (t < 0.0002 ? max(0, 2(t − 0.0001)) : t) · 0.01`.
- Per active fog (ground, sky, ceiling): `D = thickness′ ≤ 1e-6 ? 100 :
  9.966 / thickness′`; `d = min(D, max(100, falloff_end))`; `r` = `min(D,
  falloff_end)` when a ceiling is active, else `d`; `maxDist = max(d)`; `top =
  base + height`; for height ≥ 0: `hi = min(top, cam.z + r)`, `lo = min(top,
  cam.z) − r`; for height < 0: `hi = max(cam.z, top) + r`, `lo = max(cam.z − r,
  top)`; `zCeil = max(hi)`, `zFloor = min(lo)`.
- `mixed = !ground || !sky || (no negative height && !ceiling)`. `zMid =
  (zFloor + zCeil)/2`, clamped (when mixed with both) to the lower of the two
  tops.
- `A = log2(zCeil − zFloor)`, `B = log2(zMid − zFloor) − A`, `coeff_b = −B`,
  `Y = −A/B`.
- Fog light (M 0x140886F70): direction = Σ w · (1 − 0.9·cos(π·clamp01(angular
  radius / 180))) · u, `u` from the tag's pitch/yaw, or — with the flag "Use
  Floating Shadow for Fog Light" — `u = −Lbsp sun direction` and colour =
  `Lbsp sun intensity × tint`; then `L = |dir|`, `c = (L − 1)/−0.9`,
  `radius_scale = 1/(1.001 − c)`, `radius_offset = −c · radius_scale`.

### 5.3 Where fog is applied

**Opaque geometry is fogged by a screen pass**, not in its entry points.
`render_screen_atm_fog(type, projection)` X 0x83AA73E8 / M 0x140890280
`[read]`, stage 15 (after water, before transparents); skipped when the
game-state enable is off, underwater, or the type is −1:

1. **Table**: target = `atmosphere_fog_table_buffer` (256², M 54), explicit
   128 `screen_atm_fog`, vertex type 7, entry `type & 3` (0 mixed, 1
   separate, 2 functions + mixed, 3 functions + separate). `[source]`
   `GenerateAtmosphericFogTablePS`: `worldZ = pow(LUT_coeff_a · uv.y,
   LUT_coeff_b) + LUT_Z_FLOOR`, `viewDistance = uv.x² · MAX_VIEW_DISTANCE`,
   stores `(sqrt(inscatter), extinction)`; the fog integrals are in
   `include\atmosphere\atmosphere_calculate.fxh` (`ComputeExtinction =
   saturate(exp(−thickness · distance))`, height weight `saturate((fog_height −
   h)/fog_height)²`, `compute_scattering_mixed` / `_separate`).
2. **Apply**: table → PS slot 3, depth → slot 1, target = accumulation with
   read-only depth, colour write RGB, blend `ONE, SRC_ALPHA` (`inscatter + dst
   · extinction`); explicit 128 entry 4, or 5 with the fog light.
   `[source]` `CalculateAtmosphericFogPS`: world position from depth via
   `ps_view_transform_inverse` (M 0x690000), table lookup
   (`include\atmosphere\atmosphere.fxh`), output `(inscatter, extinction) ·
   ps_view_exposure.xxxw`.
3. If the blended `distance bias` < 0 the quad is drawn at the depth of a
   point |bias| ahead with a depth test, so nearer pixels are not fogged.

Table lookup `[source]` (`atmosphere.fxh`): `x = sqrt(1/MAX · |PIN_LUT(world.z)
− view_z| / (|viewVector.z| / |viewVector|))`, `y = (max(world.z − Z_FLOOR, ε)
+ log_one_over_coeff_b) · exp2_neg_coeff_a`; the stored inscatter is squared;
the optional fog light adds `exp2(log2(saturate(a · nearby_cutoff + 1)) ·
distance_falloff + log2(saturate(cos · radius_scale + radius_offset)) ·
angular_falloff) · fog_light_colour`.

**Per-vertex fog** is used only by things drawn outside the screen pass:
the single-pass entries 21–23, particles and transparents
(`ComputeAtmosphericScattering(vs_atmosphere_fog_table, …)`, then PS `color =
color · extinction + inscatter`) `[source]`. That is why type 0 is submitted
before the z prepass and again at the top of `render_transparents`, and why
opaque **no-fog** materials are deferred to the transparent list (§2.2).

### 5.4 Patchy fog

`[read]` M 0x14090D980 (`c_patchy_fog::render_patchy_fog`), queued in the
render function as a transparent at camera + forward · `atgf.Transparent sort
distance` (+28) on layer `atgf.Transparent sort layer` (+32). Drawn when the
blended sheet density > 0.001 and `atgf.Fog Bitmap` is set. 8 noise sheets:
pass 1 explicit 56 `patchy_fog` entry 1 into the two ¼-size buffers (M
55/56); pass 2 entry 0 onto the accumulation target with a depth test, blend
`INV_SRC_ALPHA, SRC_ALPHA`. Inputs from `atgf` (texture repeat rate, distance
between sheets, depth fade factor, wind function) and the blended `fogg`
(density, two tints, reference plane and intensity heights, wind direction).
`[source]` `explicit_shaders\effects\patchy_fog.fx`: `optical_depth =
dot(fade0, n0²) + dot(fade1, n1²)`, `inv_inscatter = exp2(optical_depth ·
k_ps_optical_depth_scale.x)`, colour `lerp(tint2, tint, inv_inscatter)`.
`[tag]` patchy fog enabled in 120 of 247 `fogg` tags. The per-sheet constant
builder (M 0x14090C310) did not decompile (§14).

### 5.5 Volume fog

- **Source**: transparent parts of *instanced geometry* whose
  `material_shader` has flag bit 4 `is_volume_fog` (38 kit materials use
  explicit 25's shader `[tag]`); `render_instance_part` tags them and tracks
  the nearest distance (X 0x82AA0290 / M 0x14088D060).
- `RenderFogVolumes` X 0x82968480 / M 0x1408B5310 (stage 10), when the
  blended `volume fog color intensity` ≠ 0: clears the volume-fog target (M
  57), draws those parts through the transparency renderer (entries 28
  `volume_fog_stencil` / 29 `volume_fog_depth` `[inferred]`: front and back
  linear depth into r/g `[source]`), downsamples (explicit 39) into the ¼
  target (M 58) and blurs it.
- Apply (queued transparent; X `render_volume_fog` 0x83AF4768, M 0x1408B9250 →
  0x1408B9020): explicit 25 `volume_fog` entry 0, alpha blend, `alpha =
  intensity · saturate(front − back)`, colour = `fogg.volume fog color`.
  **MCC multiplies the intensity by 32; 360 does not.**

### 5.6 Light shafts

`c_screen_postprocess::RenderLightShaftBuffer` X 0x82A2AA48 / M 0x1408BD370
`[read]`, inside post-processing. Gate: blended `fogg` light-shaft weight >
1e-4, decay ≠ 0, sun in front of the camera. Direction and colour: the
blended fog light if any, else `−Lbsp sun direction` of the camera's BSP (then
other active BSPs) with `light shaft tint color × Lbsp sun intensity`. Explicit
209 `volumetric_light_shafts` entry 0 masks the bright far pixels
(`minimum caster distance`), entry 1 marches up to 64 steps toward the sun's
screen position with the tag's decay / sample density / maximum screen
distance; the result (M 49) is added into the bloom buffer. The per-BSP
`volumetric light shaft settings` struct in the scenario BSP entry is **not
read** by this function (`[tag]` enabled in only 3 entries).

### 5.7 Weather, rain, planar fog

- `fogg.Weather effect` (+284): one effect per palette entry visible in the
  PVS (X 0x83AA6EA8 / M 0x14088F880). `[tag]` unset in all 247 `fogg` tags.
- Rain: 360 blends `scenario.weather palette[]` (+1412) by script and
  `weather dumplings` (`rain_sample_and_update` X 0x83AA4AD0 `[read X]`).
  **MCC: appears dead** — the view's rain parameters have no writer (5
  functions touch the region, all readers), and no rain explicit shader
  number appears at any scanned call site. `[tag]` weather palette and
  dumplings are empty in all 454 scenarios; the kit has 1 `rain_definition`.
- Planar fog: drawn on 360 after the atmosphere fog (X
  `render_screen_space_fogs` 0x82B47990); the MCC render function has no such
  call and the shader is a stub. `[tag]` 0 `planar_fog_parameters` tags.

## 6. Level inputs the rest of the frame reads (list)

What the level hands to everything else drawn in the frame (objects,
effects, decals, lights — round 2):

| Input | Where it lives | Readers |
| --- | --- | --- |
| G-buffer: depth, albedo (+ shader value), normal (+ 2 shader values) | stages 3–6 | static lighting of everything, screen-space lights, post-lighting decals, water refraction, fog, DOF, light shafts |
| Shadow mask (r floating sun, g object shadow, b analytic multiplier) | stage 9 | every static-lighting entry (`ps_view_shadow_mask`), single-pass composite |
| Sun per BSP: direction, intensity, "floating shadows enabled" | `Lbsp +36 / +48`, flag 0x200 | structure and object lighting, object sun-occlusion query, fog light, light shafts, decorators |
| Floating-shadow settings | `scenario.structure bsps[i]` +180 | shadow cascades |
| Per-BSP lightmap scales, `authored light probe` float | script state; `structure bsps[i]` +104 | `ps_bsp_lightmap_*` constants for objects too |
| Probes for objects | `Lbsp.probes`, `Lbsp.airprobes`, `scenario.airprobes`, `structure_meta.Airprobes`, `aulp` | object lighting |
| Baked lights | `sbsp.structure lighting_info` (`stli`): generic light definitions / instances | analytic lights of lightmapped parts; runtime lights (the `Dynamic` instances) |
| Exposure pair `(E, I)` | §7.2 | every lit shader (`ps_view_exposure`, `ps_view_self_illum_exposure`), light intensity scale |
| Atmosphere constants + 256² fog table | §5.2 | per-vertex fog of transparents, particles, single-pass materials |
| Cluster of the camera / of an object | visibility | sky choice, atmosphere and camera-fx choice, cubemap choice |
| Zone set | `scenario.zone sets[]` | active BSPs, clear colour |
| Reflection cubemaps | §9 | materials with dynamic environment maps |
| Wind | `scenario.structure bsps[i].wind` (+88) | decorators, foliage materials |
| Performance throttles | `scenario.performance throttles` (+1884), `game performance throttles` (+142) | gates read this round: decorators (0x2000), instance occlusion (0x4000), patchy fog (0x10), light shafts (0x40), floating-shadow distance (float +64) |
| Structure seams, designs | `scenario.structure seams`, `structure designs[]` | not drawn (collision / soft ceilings / water physics) |

## 7. Camera effects and post-processing

### 7.1 Where a level's settings come from

`setup_camera_fx_parameters` X 0x82B704C8 / M 0x1408BA170 →
`c_camera_fx_values::update` X 0x83A963A0 / M 0x140875C40 `[read]`. Each
parameter struct of a `camera_fx_settings` (`cfxs`) is chosen separately by
`choose_valid_parameter` (X 0x829EEE38 / M 0x140874D00): the first source
whose flag bit 0 (`use default (ignore these values)`) is clear wins:

1. the running cinematic's `cfxs`;
2. script settings (per player);
3. the rain's `cfxs`, when rain is on;
4. **the cluster's palette entry**: `sbsp.clusters[cluster].camera fx index`
   (char at cluster +26) → `scenario.camera fx palette` (+1400, 48-byte
   entries, `cfxs` reference at +4);
5. **`scenario.camera effects`** (+1804);
6. globals `default camera fx settings` (+1840).

If every source has bit 0 set, the last non-null one is used. A palette entry
can also override exposure and bloom directly (flags: bit 0 force exposure →
entry +0x18; bit 1 force auto-exposure → brightness from +0x18; bit 2 →
min/max +0x20/+0x24; bit 3 → inherent bloom +0x28 and bloom intensity +0x2C).

- There is **no spatial blend** between clusters; values ease per frame
  toward the chosen target (`s_real_parameter::calculate_new_value` X
  0x82B63898 / M 0x140874BE0: `new = cur·(1−b) + target·b`, change clamped to
  `maximum change`).
- `[tag]` the cluster's `camera fx index` is 0 in every cluster of every loose
  level BSP (1,558 clusters, 278 BSPs); the authored value is in
  `scenario.scenario cluster data[bsp].camera fx properties[cluster].type`
  (differs from the BSP value in 1,423 of 1,516 clusters). The engine reads
  the BSP field, so a previewer must take the scenario's value (§11).
- `[tag]` scenario default set in 47 roots; palette in 14 roots + 1 child
  (M10: default `m10_crash_cryo`, palette of 3 used by clusters).

**With no level / no settings** — code defaults (`set_defaults` X 0x83A95BF8 /
M 0x1408758E0): exposure 0 stops, bloom point 0.2, inherent bloom 0.2,
self-illum bloom 0.2, intensity 1, colours 1, self-illum scale 1, no LUT,
tone curve disabled. `[tag]` `globals\defaults\default.camera_fx_settings`:
exposure 0 stops (no auto, range ±1.5), bloom point 0.1, inherent 0,
intensity 0.3, large/medium/small colour 0 / 0.24 / 1, LUT
`shaders\default_bitmaps\bitmaps\default_16_color_grading` (16³, a8r8g8b8),
no tone-curve struct (identity). Tag-load fix-ups
(`c_camera_fx_settings::postprocess` X 0x83A95760 / M 0x140874480): a tone
curve without the "fixed" flag is replaced by A .15, B .5, C .1, D .2, E .02,
F .3, W 1 and left **disabled**; self-illum scale defaults to 0.3; brightness
is converted to stops (`log2(max(b, 1e-5))`, or `stored − 7.9657841` when
already fixed).

### 7.2 Exposure

`get_render_exposure` X 0x82B97C98 (inlined in M 0x1408BA170) `[read]`:

```
stops = scripted(current) + render_exposure_stops + (screen-effect exposure boost − deboost)
E     = 2^stops × (render_tone_curve ? render_tone_curve_white / 1.4938016 : 1)
```

`render_tone_curve` = 1 and `render_tone_curve_white` = 1 by default, so
**E = 0.66943 × 2^stops** — this is the previewer's 0.669, confirmed.
Self-illum: `illum_stops = (stops − preferred)·scale + preferred`, `I =
2^(illum_stops − stops)` (M 0x1408B61E0).

`current` follows the chosen `cfxs` exposure
(`s_real_exposure_parameter::calculate_new_value` X 0x82BA2FC8 / M
0x140874770): target = `exposure:stops`, or with auto-exposure (flag bit 2)
`brightness_stops + previous − meter`, clamped to [minimum, maximum], with a
delay window (history of 120 values) and a per-frame `maximum change`. The
meter is read back from a 1×1 surface three frames late; it is explicit
shader 35 `exposure_downsample` run over `aux_mini` (the bloom chain) with
sensitivity `auto_exposure_sensitivity`: `s·log2(mean L) + (1−s)·mean(log2
L)`, `L = dot(rgb, (0.3086, 0.6094, 0.0820))` `[source]`. For a still preview:
use the tag's fixed stops, or for auto-exposed tags solve the meter once.

### 7.3 Post chain, in order (MCC)

`postprocess_player_view` X 0x829F5CF0 / M 0x1408C0540 (360's
`postprocess_window` 0x829ED340 is inlined into the MCC render function)
`[read]`, shader maths `[source]`:

| Step | Shader (index) | In → out | Maths |
| --- | --- | --- | --- |
| Downscale | 29 `downsample_2x2` | 12 → 16 | |
| Bloom source | 159 `downsample_2x2_block_bloom` (entry = LUT count 0–2; +8 "fake self-illum" because the float target has no alpha) | 16 → 21 | `ps_scale` = (highlight bloom, inherent bloom, self-illum bloom × 1/32, 1); `saturate(rgb) × 8 × (point × LUT alpha + inherent + self-illum term)`; with no LUT the highlight term is 0. Fake self-illum: min 1.8, range 10. |
| Downsample | 49 `downsample_4x4_gaussian` ×2 | 21 → 22 → 23 | |
| Large / medium / small | 11 `blur_11_horizontal` + 34 `kernel_5`; 66 `bloom_add_alpha1`; 10 `add` | 23↔44; 22·c + 23 → 43; 21·c + 43 → 42 | each scaled by `bloom intensity × large/medium/small colour`; MCC also scales intensity by `clamp(921600 / (w·h), 0, 1)` above 1280×720. `kernel_5` offsets −4.1, −2.3, −0.5, 1.3, 3.1, weights 0.0195, 0.2344, 0.4922, 0.2344, 0.0195. |
| Light shafts | 209 `volumetric_light_shafts`, 159 | 12 + depth → 47 → 48 → 49, added into the bloom | §5 |
| Final composite | 18 `final_composite` (33 with DOF), entry = LUT count | s0 = 12, s2 = bloom 42, s3 = depth, s4 = DOF → display (or 69) | `c = max(accum, 0) × 8 + bloom` → hue/saturation matrix and contrast (screen effects; identity when unset) → **filmic curve** → `sqrt` → **LUT** `lerp(c, Σ wᵢ·LUTᵢ(c), Σ wᵢ)`; LUT input scaled by `(N−1)/N` + `0.5/N`. Output is 8-bit, gamma 2.0, no sRGB view. |
| FXAA | 212 `fxaa` | 69 → display | On by default in MCC (AA mode 2); replaces the 360's temporal AA (that path asserts "not implemented for D3D11", M 0x1408F9990). |

- **Filmic curve** (`SetFilmicToneCurveParameters` X 0x83AFD0A0 / M
  0x1408BDE30): tag values A shoulder strength, B linear strength, C linear
  angle, D toe strength, E toe numerator, F toe denominator, W linear white
  point; `f(x) = (x(Ax + CB) + DE) / (x(Ax + B) + DF) − E/F`, `k = 1/f(W)`;
  constants `[(AF − AE)k, (BCF − BE)k, AF, BF, DF²]`; shader `x(x·c0 + c1) /
  (x(x·c2 + c3) + c4)`. If any of the seven is ~0 or the curve's enabled flag
  (bit 5) is clear the constants are (0, 1, 0, 0, 1): identity.
- **Colour grading** (`SetColorGradingParameters` X 0x829B78E0 / M
  0x1408BDB30): up to two 3D LUTs, from `cfxs.color grading texture` (+240);
  a change cross-fades linearly over `render_color_grading_fade_time` = 10 s;
  a screen effect's LUT can take the weaker slot.
- **SSAO is not drawn.** 360: `c_render_ssao::render_ssao` (X 0x82BAF918) has
  no code caller (only function-table references). MCC: no `ssao*` surface,
  and explicit shaders 97, 98, 154 appear as an immediate at none of the 79
  `set_explicit_shaders` call sites; the `ssao`/`hdao` compute shaders are
  stubs (§12). The scenario's `global ssao` reference (+1836; set in all 454
  kit scenarios `[tag]`, and defaulted to `globals\defaults\default` by the
  scenario postprocess, M 0x140116358) has no drawing consumer.
- **Not found**: vignette, film grain, lens dirt (no such step in the
  composite), bloom "star" pass (`aux_star` is never bound).
- Depth of field only from scripts / observer; off otherwise.

### 7.4 Other per-level picture settings

| Setting | Source | Consumer |
| --- | --- | --- |
| Exposure boost/deboost, hue, saturation, contrast, gamma, colour filter/floor/replace, bloom motion "suck", an extra LUT | `area_screen_effect` tags sampled by `screen_effect_sample` (M 0x1403BDC50), including `scenario.global screen effect` (+1820; set in 2 scenarios `[tag]`) | exposure offset; the composite's colour matrix (`c_hue_saturation_control` X 0x83A319F8 / M 0x1408725A0); bloom source |
| Clear colour | zone set `sky clear color` (+400) with flag bit 4 | §1 |
| Light shafts | current atmosphere values (intensity, decay) and `structure bsps[i].volumetric light shaft settings` | §5 |

### 7.5 MCC settings

This exe is the standalone tools build: no quality presets, no
"enhanced/original" toggle, no shadow-resolution or SSAO option was found
(string search plus the writers of the surface table). What changes the frame
is console state (hs globals table M 0x1422F8750): `render_postprocess`,
`render_bloom`, `render_tone_curve`, `render_tone_curve_white`,
`render_exposure_lock`, `render_surface_LDR_mode`, `render_HDR_target_stops`,
`enable_fake_self_illum_bloom`, `use_hdr_bloom_scaling`,
`hdr_bloom_intensity`, `render_color_grading_fade_time`,
`render_screen_effects`, and the hs function `mlaa_mode` (AA mode; default 2 =
FXAA). The retail MCC DLL may add host graphics settings; it was not read.

## 8. Water

### 8.1 Storage

| Item | Rule |
| --- | --- |
| Which parts are water | A part with `part flags` bit 0 `is water surface`, on **cluster meshes only**: `update_water_structure_part_list` (X 0x829FFA38 / M `sub_1408A18B0`) walks visible clusters → cluster mesh → parts, and keeps those whose material is water (max 512). Instanced geometry is never scanned. `[read]` |
| Water material test | `GetMaterialIsWater` (X 0x83AC54D0 / M `sub_1408AAEE0`): a `material` whose `material_shader` has flag 5 (`is_water`), or legacy group `rmw `. `[read]` Kit shaders: `materials\water\water` (8 materials), `water_lighting` (10), `water_complete` (3) `[tag]`. There are no `shader_water` tags. |
| Geometry in loose tags | The cluster mesh's `per mesh temporary[]`: `raw vertices`, `raw indices`, and `raw water data[0]` (`raw water indices`, `raw water vertices.base texcoord`); `meshes[].water indices start[part]`. `[tag]` `z11_valhalla_bsp01`: 12 cluster meshes (its only cluster geometry), one part each with flags `is water surface` + `do not include in static lightmap`, material `valhalla_water_river`. `water bounding box block` is empty in all 2,954 sbsps. |
| Built at load | `sub_1404E3F80` (render-geometry build) fills `water structured buffers[mesh]`, 192 bytes per triangle: `pos[3]` float3 @0, `tex[3]` float2 @36, `nml[3]` @60, `tan[3]` @96, `btex[3]` float2 @132 (the raw water vertex `base texcoord`), `lmtex[3]` float2 @156 (lightmap texcoord), `wscl[3]` float @180 (raw `vertex color`.x). `[read]` |
| Water physics | `structure_design` (`water groups`, `water instances`) — not drawn. |

### 8.2 Passes

Stage 14: after static lighting, lights and post-lighting decals; before the
screen fog and transparents. `c_water_renderer::render_water` M 0x1408A0010
`[read]`:

| Step | 360 | MCC |
| --- | --- | --- |
| Setup | `setup_for_frame` X 0x829A7B08 | `sub_1408A1370`: part list, camera-underwater test, matrices |
| Occlusion | `render_water_occlusion_boxes` X 0x82BAF478 | a null stub — every listed part is visible |
| Ripples | `animate_water_ripples` X 0x82955968 | M 0x14089DD20: only when interaction is on and a ripple was added recently; explicit 241 into the height / slope surfaces (M 52 / 53) |
| Tessellation | memexport (`render_tessellation` X 0x83AB3AF8, entry 18 / pass 10) | a **compute shader**: explicit 239 `d3d11_water_tess`, input = the mesh's triangle buffer (slot 4), output = per-part vertices (stride 64) + indirect args, `Dispatch(ceil(tris / 64), 1, 1)` |
| Colour | `render_shading` X 0x83AB4020 (pass 11) | `material_submit(material, vertex type 18 water, entry 2 + 2·ripple_active, pass 11)`; the vertex shader reads the compute output by `SV_VertexID`; `DrawInstancedIndirect` |
| Depth | resolve | the same draw with no pixel shader and no colour target, depth write on — so fog and transparents see the water surface |

- MCC's water material entries are **positional, not the enum's 18/19**
  `[tag]` `[source]`: 0 stub, 1 compute, **2/3 non-interactive**, 4/5
  interactive (ripple). MCC always uses 2 or 4 (the refractive variants).
- Colour-pass state `[read]`: the pre-water accumulation buffer is copied
  (the target is double-buffered) and bound as `tex_ldr_buffer` (s12); depth
  as `tex_depth_buffer` (s13); read-only depth, test without write; cull mode
  2 (3 when the camera is underwater); colour write RGB; the refractive pixel
  shader returns alpha 1, so it overwrites.
- Lighting: the lightmap externs and constants of §3 are submitted
  (`SetLightmapCompressionConstants` is called from `render_water`); `[source]`
  the lightmap enters only as an intensity
  (`sample_lightprobe_texture_intensity_only`: direct + indirect colour +
  floating-sun analytic term) and only in `water_lighting`.
- Reflection: the material's own `reflection_map` cube. No atmosphere code in
  the water shader.
- Tessellation rule `[source]` `explicit_shaders\water\water_tess_dx11.fxh`:
  per triangle a visibility test, then a level from the first edge only
  giving 1 / 4 / 16 / 64 triangles; MCC passes the level cap 4 as a literal
  (the material's `wave_tessellation_level` is unused `[read]`).
- Underwater: in MCC the flag only flips the cull mode and gates the screen
  fog, distortion and transparents; the 360's underwater fog pass has no MCC
  counterpart.

### 8.3 The faithful minimum for a still surface

Skip with no visible change: occlusion, ripple update and its buffers, the
underwater path; use entry 2. Draw the cluster part's triangles through the
water vertex shader **unsubdivided** — exact when the material's displacement
heights and choppiness are 0, otherwise the waves are coarser within 40 world
units (the only thing tessellation adds). Keep: a copy of the scene colour
and the depth texture (refraction), and the depth-only draw if fog or
transparents follow.

| MCC id | Constant `[source]` | Value `[read]` |
| --- | --- | --- |
| 0x870000–3 | `k_ps_water_view_xform_inverse` | transpose(inverse(world → clip with the sub-pixel jitter translate)) |
| 0x870004 | `k_ps_water_player_view_constant` | player window `(x0, y0, w, h)`; (0, 0, 1, 1) for one view |
| 0x3B0000 | `ps_pixel_size` | `(1/w, 1/h, 0, 0)` |
| 0x860000 | `k_ripple_buffer_radius` | 10 |
| 0x9A0000–3 (compute) | camera position, forward, diagonal; `(index start/3, triangle count, 4)` | only if the compute tessellation is reproduced |

Plus the usual view constants, the §3 lightmap constants, and the material's
own parameters (wave arrays, `reflection_map`, fresnel pair, `water_color_pure`,
`water_diffuse`; time-driven ones are ordinary material functions). `[source]`
key lines: fresnel `saturate(fresnel_intensity · (fresnel_dark_spot −
saturate(dot(I, N)))²)`; refraction transparency `saturate(exp2(water_murkiness
· negative_refraction_depth)) · saturate(refraction_extinct_distance / camera
distance)`; `output = lerp(refraction, reflection, fresnel) + diffuse`, then
exposure.

## 9. Structure-attached visuals

### 9.1 Decals on structure

| Topic | Rule |
| --- | --- |
| Storage | `scenario.decals` (+920, 60 bytes: palette index, flags, manual BSP flags, rotation quaternion, position, scale x/y, cull angle) and `decal palette` (+932 → `decal_system`). `[tag]` 383 decals, all in 8 child scenarios. |
| Geometry | **Projected at runtime**, not baked: `DecalManager::InitializeForNewStructureBSP` (X 0x830B6668 / M `sub_14025D6D0`) → `CreateFromScenario` (X 0x830BBED0 / M `sub_14025C250`, max 2,048) for each decal whose manual-BSP flags are 0 or intersect the active BSPs; `BuildDecalGeometry` (X 0x830BA518) collects structure and Havok triangles and clips them. `[read]` The sbsp's baked decal blocks (`runtime decals`, `preplaced decal*`) are empty in all 2,954 sbsps `[tag]`. |
| When | `DecalManager::RenderDecals(false)` in the albedo stage (after structure, objects, sky; writes albedo RGB and normal RG — colour-write masks per target); `RenderDecals(true)` after lighting, before water. A decal system draws in the call matching its flag bit 0. `[read]` M 0x14025EC50 |
| State (MCC) | depth test without write, with bias; no culling; blend from the decal's material; `material_submit(decal_system's embedded material, vertex type world or flat world, entry 0, pass 8)`. `[read]` |

### 9.2 Reflection cubemaps

- Entry: material externs 26 / 27 (`texture_dynamic_environment_map_0/1`) →
  `MaterialSubmitDynamicCubemap(slot, index, bsp)` X 0x83B05378 / M
  `sub_1408CA520` `[read]`. **Both externs bind the same cubemap; there is no
  second map and no blend.**
- Bitmap: in a cinematic that names one, that bitmap; otherwise
  `scenario.structure bsps[bsp].bsp specific cubemap` (+72), image = the index
  below, only if that image is a cube. On failure nothing is bound (no
  `rasterizer_globals` fallback in this function).
- Index: a cluster part uses `clusters[c].cluster cubemaps[0].cubemap bitmap
  index` (`get_cluster_cubemap_index` X 0x83AC5770 / M `sub_1408A9550`); an
  instance part its `cubemap 0 bitmap index` (+138); an object the nearest
  cluster cubemap's index (`search_for_cubemap_sample_in_cluster` X 0x82B96F30
  / M `sub_1408A9620`).
- `c_camera_space_cubemaps` (stage 4) keeps a sample per player window; on
  360 only water consumed it; in MCC the sample array is referenced only by
  its initialiser and updater — computed, unused.
- **Kit reality** `[tag]`: `scenario.cubemaps` is empty in all 454 scenarios;
  `cluster cubemaps` has 0 elements in all 2,954 sbsps; every instance index
  is 0; `bsp specific cubemap` is set on 154 BSP entries. And **no material
  uses the externs**: 0 of 457 `material_shader` tags have a non-zero `bitmap
  extern mode`, and `ps_dynamic_cubemap_blend` is declared but never
  referenced in source. Every reflection in the kit's levels is the
  material's own `reflection_map` (`srf_blinn.fx`: `reflectionMap.rgb ·
  reflection_color · reflection_intensity · mask · reflectionMap.a`). A level
  previewer needs no cubemap system.

### 9.3 Wind

`get_wind_definition(camera)` X 0x82B9D290 / M `sub_1416B3960`:
`structure bsps[BSP at the camera].wind` (+88), else globals `default wind
settings`. `s_wind_definition::update` (X 0x82B46600 / M `sub_1403C2830`)
evaluates the tag's direction / speed / bend / oscillation / frequency
functions over time; `setup_wind_constants` (X 0x82B46E90 / M
`sub_1416B39D0`) sets `wind_data` = (scroll.xy, 1/gust size, 0), `wind_data2`
= (sin·bend, cos·bend, oscillation, t) and the gust-noise bitmap on vertex
texture 2. **Called only from `render_decorators`; only decorator shaders
include `wind.fxh`** `[read]` `[source]`. `[tag]` 47 BSP entries in 13
scenarios set a wind tag.

### 9.4 Decorators, lights, light cones (placement only; round 2)

- **Decorators**: authored in the scenario (usually a `*_decorators` child):
  `decorators[0].sets[]` { `decorator set`, `placements[]` } `[tag]` (37
  scenarios; `z11_valhalla_bsp01`: 8 sets, 26,646 placements). The sbsp's
  runtime form (`clusters[].decorator groups` +68, `decorator sets` +684,
  `decorator instance buffer` +696) is **empty in every loose sbsp** and built
  at BSP connect (`structure_bsp_build_decorators_from_scenario` X 0x82DEE300
  `[read X]`). Drawn in stage 5 per visible cluster and group: explicit
  shader by set type (47, 70–73, 82, 203), vertex type 15, depth test +
  write, stencil mode 9; all lighting in the vertex shader. Level inputs: sun
  direction and mean intensity from the `Lbsp` (when its flag 0x200 is set),
  up to 8 simple lights, wind.
- **Lights a level adds beyond the lightmap**: (1) `stli.generic light
  instances` (+16, 96 bytes: definition index, runtime light, `light mode`
  Dynamic / Static / Analytic, origin, forward, up, fades), placed as light
  objects at BSP load (X `lights_initialize_for_new_structure_bsp` 0x84AC46B0
  `[read X]`; MCC equivalent not located) — `[tag]` WH: 363 instances, 357
  Static, 6 Dynamic; `runtime definition` is unset on every sampled instance;
  (2) sbsp marker lights (`markers`, `marker light palette`); (3) cheap
  lights (`clusters[].cheap light marker refs` → `sbsp.cheap light
  references`, empty in loose sbsps); (4) `structure_meta.Light Cones` /
  `Effects markers` (M10: 310 / 974). Dynamic lights are drawn by
  `RenderScreenspaceLights` (stage 13).
- **Light cones**: `scenario.scenario attached light cones` (+696) exists but
  is empty in all 454 scenarios; cones come from `structure_meta`.

### 9.5 Weather, rain, wetness

- Rain and its splash ripples are effectively **not drawn in MCC** (§5.7):
  the occlusion view is still called but gated on an intensity nothing
  writes; the splash-ripple step only sets and clears the target.
- Wetness: `render_wet` is a stub in MCC, material shaders contain no wetness
  code `[source]`, and the kit has 0 `scenario_wetness_bsp_data` tags (276
  dangling references). Nothing to draw.

## 10. Scenario structure: what the 454 scenarios and 2,954 BSPs are

All `[tag]`, from sweeps (`deps` / `inspect --json`) over every `.scenario`,
`.prefab` and `.scenario_structure_bsp` in the kit unless a smaller set is
named. `M10` = `environments\solo\m10_crash`, `GV` = `levels\multi\ca_gore_valley`.

### 10.1 Scenarios: roots and children

A scenario is a **child** when another scenario lists it in `child
scenarios[i].tag` (scenario +0).

| Class | Count | Identified by |
| --- | --- | --- |
| Level roots | 51 | not a child, `map id` ≠ 0: 10 campaign, 25 `type` multiplayer, 16 firefight / Spartan Ops (`type` solo + flag `survival`) |
| Children | 400 | target of some `child scenarios[]`: depth 1: 324, depth 2: 70, depth 3: 6; 21 have children of their own |
| Shared cache | 3 | `levels\shared\cache\*`, `map id` 0, no children |

- `type` does not mark a child (398 children are `solo`, including
  multiplayer ones); `map id` is 0 in 399 of 400 children.
- Children carry no world structure: `structure bsps` and `scenario cluster
  data` are non-empty in 1 child; `zone sets`, `zone set pvs`, `structure
  designs`, `structure seams`, `new lightmaps`, `atmosphere globals` in 0;
  `skies` in 4.
- Children are layers by discipline. M10 (17 files): root (24 BSPs, 14 zone
  sets, 2 skies, camera-fx palette 3) + `_gameplay`, `_end`, `_audio`, `_fx`
  (+ 2 grandchildren), `_art` (**atmosphere palette 16, atmosphere dumplings
  20**), `_narrative`, `_animation`, `_beacon`, `m10_streaming`, three `_ics`.
  GV (10 files): root (2 BSPs, 1 zone set, 1 sky) + `_spawns`, `_ordnance`,
  `_dom`, `_atmosphere_dumplings` (palette 2, 1 dumpling), `_audio`,
  `_blam_escape`, `_decals` (13 decals, palette 2), `_decorators` (3 sets,
  1,144 decorators), `_effects`.
- **Palettes are split across children and a child's indices are
  child-local**: the dumpling atmosphere index is in range of the same tag's
  palette in 21 of 21 scenarios that have dumplings (M10 `_art` uses index 15
  while the root's palette has 1 entry). The engine merges every child into
  one scenario at load and remaps those indices — §10.5.

### 10.2 BSPs: level BSPs and prefab bodies

| Class | Count | Referenced by | Size (median / max) |
| --- | --- | --- | --- |
| Level BSPs | 278 | `scenario.structure bsps[i].structure bsp` (281 references, 1 dangling) | 16.6 MB / 135 MB |
| Prefab bodies | 2,676 | the `.prefab` tag of the same path stem, `bsp reference` (one each) | 199 KB / 7.4 MB |
| Unreferenced | 0 | | |

- BSPs per root: campaign 17–30 (prologue/epilogue 1), multiplayer 1–2,
  firefight 1–13.
- **Prefabs are placed by the level BSP**: `sbsp.external references[]`
  (+1460, 112-byte elements): `prefab reference` (`prfb`), `name`, `scale`,
  `forward`, `left`, `up`, `position`, override flags and policies. 71,734
  references in 217 of 278 level BSPs; every on-disk prefab is used; 139
  references (21 paths, 10 BSPs) dangle; prefab BSPs themselves have 0
  external references. Prefab folders: `environments\shared\prefabs` 1,533,
  `levels\dlc\shared\prefabs` 216, `levels\dlc\prefabs` 209, the rest under
  `<level>\prefabs\<name>\`.
- A prefab BSP has no clusters or leaves: only `instanced geometry
  instances` (5,372 in total), `render geometry.meshes`, `materials` and the
  instance definitions in `resource interface`.
- **The loose level BSP does not contain its prefabs' geometry.** Own
  instance count + Σ (prefab BSP instance counts over the external
  references) equals `Lbsp.instances.count` in 273 of 275 level BSPs with
  lightmap data (all 217 with external references; own count alone equals it
  in none of those). GV: 890 + 2,059 = 2,949.

### 10.3 The prefab merge (what the engine does at load)

**Is prefab geometry baked into the sbsp? In a cache build yes, in loose
tags no.** The merge below runs when a level sbsp is loaded from loose tags
(the tools build, i.e. every time the game or an editor opens the level) and
again at cache-build sync, so a built map's sbsp already contains the prefab
instances and meshes `[read]` `[inferred for the cache contents]`. The kit's
loose level sbsps hold only their own instances `[tag]`. What *is* stored
merged in the kit is the lightmap tag: `Lbsp.imported geometry` contains the
level's and the prefabs' meshes and `Lbsp.instances` covers the merged list.

A prefab placement is one `sbsp.external references[]` element (+1460, 112
bytes):

| Offset | Field | Use |
| --- | --- | --- |
| +0 | `prefab reference` (`prfb` → its `bsp reference`) | the prefab BSP |
| +16 | `name` | prefix of merged instance names |
| +20 / +24 / +36 / +48 / +60 | `scale`, `forward`, `left`, `up`, `position` | the placement matrix |
| +72…+82 | `mesh count`, `mesh block index`, `light count`, `light instance block index`, `dynamic object count`, `dynamic object block index` | runtime: first merged instance index and count, etc. (0 in loose tags) |
| +84 / +108 | `override flags` / `instance flags Mask` (`instanced_geometry_flags`) | per-flag override of the prefab instances' flags |
| +88 / +89 / +90 / +91 | `override pathfinding policy`, `override lightmapping policy`, `override imposter policy`, `override streaming priority` | applied when the matching bit of +110 is set (streaming priority never) |
| +92 / +96 / +100 / +104 | `override lightmap resolution scale`, `override imposter transition distance`, `override imposter brightness`, `override light channel flags` | same |
| +110 | `instance policy mask` (`prefabOverrideFlags`) | which of the above apply |

There is **no material override and no per-placement lightmap data** in the
reference: materials come from the prefab BSP (merged by name into the
level's list), and lightmap records / UVs are in the level's `Lbsp` at the
merged instance index.

`structure_bsp_handle_external_references` X 0x82DE9C50 / M 0x14015AD40 →
`PrefabBuilder::AddExternalReferencesToBSP(bsp, clusterChanged, parentMatrix,
depth)` X 0x82DE7B20 / M 0x140151AB0 `[read]`, checked by simulating it on
loose tags and comparing with the `Lbsp` (below).

**When.** From the sbsp group's `preprocess_tag` on load (and from
`postprocess_tag_on_sync` for cache builds, so cache BSPs are already merged
`[inferred]`), only if `sbsp.flags` (+88) has bit 0 `has instance groups` and
not bit 2 `external references converted to io` (the done marker). `[tag]`
all 217 level BSPs with references have flags = 1.

**Algorithm**, for each `external references[n]` in block order:

1. `M = parentMatrix × reference matrix` (the reference's scale / forward /
   left / up / position at +20).
2. Load `<prefab reference>.prefab` and its `bsp reference`; on failure skip
   this reference (nothing is removed, no index gap is left).
3. If level mesh count + prefab mesh count ≥ 2,048, skip (tested on every
   reference, repeats included).
4. **First time this prefab BSP is seen**:
   1. pad the level's `compression info` until its count equals the mesh count;
   2. append the prefab's `emissive materials`;
   3. **materials**: for each prefab material, reuse the first level material
      with the same group and (case-insensitive) name whose +16 is −1 and the
      prefab's is too, else append a copy → `remap[]`;
   4. for each prefab mesh `m`, in order: append the mesh (parts re-pointed
      through `remap[]`, sorting positions re-indexed, `mesh flags = 0x8 |
      (src & 0x3300)`), append `compression info[m]`, append the instance
      definition `m` with `mesh index` / `compression index` = the new
      indices, `external_index` = n, flag `external reference mesh`.
5. **Every reference**: for each prefab instance `j`, in order, append a copy
   with the fields below; add it to the clusters it touches.
6. Every reference: append the prefab's `instance imposter infos` (kept
   index-aligned with instances) and its environment objects.
7. Recurse into the prefab BSP's own references with `M` (pre-order; depth
   limit 6). `[tag]` no kit prefab BSP has references, so this never happens.

Then: instance groups (`cluster to instance group spheres`, `instance group
to instance spheres`, both mopps) are rebuilt over all merged instances;
`Instance Geometry Tag Instance Count` (+680) = the merged count; `base
material count` (+1488) = the pre-merge material count.

**Per merged instance** `[read]`:

| Field | Rule |
| --- | --- |
| transform (+0…+51) | `M × prefab instance`: scale = product; rotation = `M.rot · inst.rot`; position = `M.scale · (M.rot · inst.pos) + M.pos` |
| `instance definition` (+52), `mesh_index` (+60), `compression_index` (+62) | the appended definition / mesh / compression info |
| `flags` (+54) | `(inst & (override | ~mask)) | (override & mask)`, override = reference +84, mask = +108 |
| policies (mask = reference +110) | bit 0 pathfinding (+88 → +132), bit 1 **lightmapping** (+89 → +133), bit 2 imposter (+90 → +134), bit 3 lightmap resolution scale, bit 4 imposter transition distance, bit 6 imposter brightness, bit 5 light channels |
| bounding sphere (+104, +116) | centre = `M · prefab centre`; radius × the reference's scale |
| bounds (+80) | AABB of the prefab instance's 8 bound corners through the reference matrix |
| `name` (+148) | `"<reference name>||<instance name>"` |
| everything else | copied (`cubemap 0 bitmap index` untouched) |

**Index mapping.** With `n` own instances and `C_k` the instances appended by
reference `k` (0 if skipped):

- merged instance index of prefab instance `j` of reference `i` = `n + Σ_{k<i}
  C_k + j`;
- merged mesh index of prefab mesh `m` = level mesh count + (mesh counts of
  earlier **distinct** prefab BSPs in first-reference order) + `m`;
- compression index = mesh index.

**Verification** `[tag]`. Simulated over every kit level BSP with external
references and compared with each `Lbsp.instances[i]` on `mesh index` (+20)
and `instance world-space position` (+24, which is the instance's **bounding
sphere centre**, not its pivot): **217 of 217 BSPs, 186,198 of 186,198
instances match** (position within 1e-3 world units; GV 2,949 / 2,949).
In all 217: `Lbsp.imported geometry.meshes.count` = merged mesh count + `Lbsp
+300`; `Lbsp +296` = merged material count (GV 91 → 101); GV's `Lbsp` holds
the level's 848 meshes at the same indices and the 225 prefab meshes at the
predicted ones with `render method index == remap[prefab index]`. So **part
material indices in the `Lbsp` geometry index the merged material list**,
which the previewer must rebuild with step 4.3. Overridden lightmapping
policies agree with the `Lbsp` record kind (425 of 425 checked). `Lbsp +300`
"extra meshes" are non-zero in 3 BSPs (4, 5, 13 meshes with no vertices and
unreferenced) and can be ignored. The simulator used is in scratch
(`r1-h4/pf/merge.py` for this session).

### 10.4 The scenario's BSP entry and zone sets

`scenario.structure bsps[i]` (+164, 336 bytes), swept over 281 entries:

| Field (offset) | Populated |
| --- | --- |
| `structure bsp` (+0) | 281 |
| `structure metadata` (+32, `smet`) | 279 (equals the sbsp's own `structure meta data` in 279 of 280) |
| `flags` (+68) | `make all shadows blob` 95, `disable streaming subregions` 20, `do not desaturate decorators` 18, `never lightmap` 11, `per vertex only lightmap` 5 |
| `default sky` (+70) → `skies[]` | ≥ 0 in 221, −1 in 60 |
| `bsp specific cubemap` (+72, bitm) | 154 |
| `wind` (+88) | 47 (13 scenarios) |
| `authored light probe` (+104) / `vehicle …` (+120) | 158 / 8 |
| `volumetric light shaft settings` (+144) | enabled in 3 |
| `floating shadow settings` (+180) | initialised in all; 1 cascade in 269 |

The entry has no lightmap, lighting-info, design or seams reference: those
are `scenario.new lightmaps`, `sbsp.structure lighting_info`,
`scenario.structure designs[]` (`sddt`, 47 roots) and `scenario.structure
seams` (`stse`, 52).

`scenario.zone sets[]` (+256, 416 bytes; 343 sets in 52 scenarios):

| Offset | Field | Notes |
| --- | --- | --- |
| +264 | `flags`: bit 3 `disable sky clearing`, bit 4 `override sky clear color` | only 0x0 (180 sets) and 0x10 (163) occur |
| +268 | `bsp zone flags`: bit i = `structure bsps[i]` | 1–11 BSPs per set — **these are the BSPs active together** |
| +272 | `structure design zone flags` | non-zero in 229 |
| +332 | `streaming_reference_tag` (`SDzs`) | 337 |
| +400 | `sky clear color` (real_rgb) | with the override flag: (0,0,0) in 83, 0.15 grey in 13 (all M10) |

A zone set has no lightmap, sky, cubemap or camera-fx field. M10 zone set 0 =
BSPs 00, 02, 04, 06; zone set 2 = 08, 10, 12, 14, `42_skybox`, `30_beacons_b`.
GV has one set (`mp`, both BSPs).

### 10.5 The child-scenario merge (what the engine does at load)

`ScenarioTagsLoad` X 0x82C4B980 → `ScenarioLayerTree::LoadAndMerge` X
0x82CEF7D8 / M 0x1401B2440 (with `Merge` X 0x82CF1320 inlined) `[read]`;
`MergeChildrenRecursive` X 0x82CF1520 / M 0x1401B2A90 `[read]`;
`ScenarioTagMerger::Merge` X 0x8311D130 / M 0x14056D260 `[read]`;
`ScenarioTagMerger::BlockMerge` X 0x8311BBC0 `[read X]` (M 0x14056BB20,
located by its strings, body not re-read); `BlockAllowsDuplicates` X
0x8311B2B8, `BlockShouldBeSkippedForMerge` X 0x8311B400,
`FixupBlockReferencesRecursive` X 0x8311C7B0 `[read X]`.

1. The root is loaded without its children; `LoadHierarchy` loads every
   `child scenarios[].tag` recursively into a tree.
2. The root is **copied**; outside a cache build the copy is renamed
   `<root>_merged` and becomes the global scenario. The log reads `Merging
   scenario '%s'...`.
3. **Pre-order, depth-first, in `child scenarios[]` order**: the root itself
   is merged into the copy "trivially" (identity index map), then each child,
   then that child's children.
4. Merging one scenario (RHS) into the copy (LHS), block by block:
   - the root struct and any block with a maximum of one element are merged
     *in place*: their sub-blocks recurse; a scalar field that differs is
     only logged and **the LHS (root) value stays**;
   - the script blocks are skipped (`hs_scripts`, `hs_globals`,
     `hs_references`, `hs_source_files`, `hs_syntax_datum`), and the child
     references block itself;
   - every other block: each RHS element is **appended** to the LHS block —
     unless the block forbids duplicates and an equivalent LHS element
     exists, in which case the RHS index maps to that element. Outside a
     cache build only the 16 object-type palettes, the character palette, the
     big-battle creature palette and `hs_source_reference` forbid duplicates;
     in a cache build every block does. Past the block's maximum the element
     is dropped with `%s has exceeded the maximum number of entries (%d).
     Excessive data has not been merged!`.
5. After each non-trivial merge, every block-index and block-flags field
   (field types 41–49) of the merged data is rewritten through the
   RHS-index → LHS-index map of the block it points at. A reference into a
   block the child does not have (e.g. a BSP index, the child having no
   `structure bsps`) has no map entry and is left as is — it is already in
   the root's index space `[inferred from the map lookup]`.
6. The merged scenario's `child scenarios` block is emptied and the tag
   postprocessed.

Consequences for a previewer:

- **Root-space indices address the merged block order**: root elements
  first, then each child's in pre-order. `[tag]` `m60_rescue`'s root has an
  empty `atmosphere` palette and cluster atmosphere indices up to 1; its
  first child `m60_art` holds the palette (32 entries, 28 dumplings), so the
  root's index 1 is `m60_art.atmosphere[1]`.
- A child's own references to its own palettes can be resolved child-locally
  (equivalent to the remap).
- Object placements, object names, decals, decorators etc. all arrive this
  way: the roots hold a small part of the kit's placements.
- Not read: `PreprocessForMerge` / `PostprocessAfterMerge` (per-layer hooks),
  and `CheckEquivalence`'s exact field comparison.

### 10.6 Size and what can be skipped

- Load by zone set: a campaign scenario lists 17–30 BSPs but a zone set
  activates few (1–11 per set kit-wide; the two M10 sets sampled hold 4 and 6
  of its 24).
- With a valid lightmap the engine draws from `Lbsp.imported geometry`, so
  the sbsp's and the prefab BSPs' own vertex data need not be decoded — only
  their instance lists, instance definitions (mesh numbering), materials and
  clusters. That roughly halves what has to be read.
- No kit material samples the engine's reflection cubemaps (§9.2);
  reflections are per-material `reflection_map` bitmaps. Scenario decals are
  few (383 kit-wide): level "decal" detail is geometry — transparent
  materials on instanced geometry whose transparent-shadow policy sends them
  to the shadowed-transparent list drawn in the albedo stage (§2.2)
  `[inferred; the policy tally over kit materials was not taken]`.

### 10.7 What a previewer must load (campaign and multiplayer alike)

1. The root `.scenario`, then every `child scenarios[]` recursively (M10: 16
   children, depth 2; GV: 9), merged in the order of §10.5.
2. Pick a zone set → `bsp zone flags` gives the BSP indices, `flags` bit 4 +
   `sky clear color` the clear colour.
3. For each active `structure bsps[i]`: the `structure bsp`; each
   `external references[]` → `.prefab` → prefab BSP, merged as in §10.3; the
   `materials[].render method` of both.
4. Lightmap: `new lightmaps` → `lightmap BSP references[i]` (same i) → the
   `Lbsp` and its bitmaps; if valid, draw from `Lbsp.imported geometry`.
5. Baked lights: `sbsp.structure lighting_info`.
6. Sky: `structure bsps[i].default sky` → `skies[].sky` (a `.scenery`).
7. Atmosphere and camera: `atmosphere globals`, `camera effects`, then the
   per-cluster indices in `scenario cluster data[i]` into the `atmosphere` and
   `camera fx palette` blocks, and the `atmosphere dumplings` of whichever
   child holds them (with that child's palette).
8. Optional, round 2: decorators, decals and objects from the children;
   `bsp specific cubemap`, `authored light probe`, `wind`, `instance imposters`.

## 11. What loose tags lack

What the engine computes at load (or a cache build stores) and a previewer
reading loose tags must therefore redo. Evidence is `[tag]` unless marked.

| Missing in loose tags | Evidence | What to do |
| --- | --- | --- |
| **Prefab geometry in the level BSP**: merged instances, meshes, compression infos, materials, instance definitions | own + prefab instance counts = `Lbsp` count in 273 of 275 level BSPs; `sbsp +680` and `+1488` are runtime fields | Run the merge of §10.3 (verified 186,198 / 186,198 instances). Needed even to *index* the lightmap records and the `Lbsp` parts' materials. |
| **GPU vertex / index buffers** | `api resource` null in all 2,954 sbsps and all 422 `Lbsp` | Build streams from `per mesh temporary[].raw vertices` / `raw indices`; decompress instance-definition meshes with their compression info. |
| **Lightmap UV stream** | sbsp `lightmap texcoord` all zero; `vertex buffer index` of `per_instance_lightmap_texcoords` is a load-time value | Draw from `Lbsp.imported geometry`; per instance use `per_instance_lightmap_texcoords[i].texture coordinates (concise)`. |
| **Per-cluster atmosphere / camera-fx / weather indices** in the sbsp | −1 / 0 / 0 in all 1,558 clusters of 278 level BSPs, while `scenario.scenario cluster data` differs (atmosphere in 244 of 1,516 clusters, camera fx in 1,423) | The engine reads the sbsp fields (§5.1, §7.1); take the values from `scenario cluster data[bsp]` (`atmospheric properties[c].type`, `camera fx properties[c].type`). That a load step copies them is `[inferred]`. |
| **Child scenarios merged into the root** | palettes and placements live in children with child-local indices; root-space indices address the merged order (`m60_rescue`) | Reproduce the merge order of §10.5: root elements, then each child in pre-order; resolve a child's own indices child-locally. |
| **Sky `active on bsps`** | runtime-derived `[read]` (§4.1) | Use `structure bsps[i].default sky`. |
| **Material postprocess** | `postprocess definition` empty in all 161 materials sampled (and all 6,977 per the object work) | Already ported (`c_material::postprocess`). Note `Lbsp` geometry's part materials index the *merged* list. |
| **Decorator runtime form** | sbsp `decorator sets`, cluster `decorator groups`, `decorator instance buffer` empty in all 2,954 sbsps | Round 2: build from `scenario.decorators[0].sets[].placements`. |
| **Decal geometry** | sbsp decal blocks empty in all 2,954; projected at runtime `[read]` | Round 2: project `scenario.decals` onto the structure. |
| **Cluster cubemaps** | `cluster cubemaps` empty in all 2,954 sbsps; `scenario.cubemaps` empty in all 454 | Nothing: no kit material samples them (§9.2). |
| **Light objects for `stli` instances** | `runtime definition` unset on every sampled instance | Round 2. |
| **Instance groups / cluster buckets over prefab instances** | loose blocks cover own instances only | Visibility only; a previewer can draw every instance of the active BSPs. |
| **Wetness data** | 276 references, 0 tags | Nothing (dead in MCC). |
| Prefab BSPs' `stli` and imposter tags | 2,676 references each, 0 files | Nothing: prefabs are lit through the level's `Lbsp`. |

Two traps that are not "missing" data:

- **Stale or absent lightmaps.** 11 of 275 level `Lbsp` fail the checksum
  test of §3.2 and 9 have no bitmaps; `m05_prologue`, `m95_epilogue` have no
  `sLdT`. By the code those BSPs take the no-lightmap path: every sampled
  sbsp mesh has `lighting policy` = `vertex color`, which selects entry 17,
  which no material compiles — i.e. the part is **not drawn in the lighting
  pass** and the pixel keeps the clear colour, while `setup_default_lighting`
  has prepared default-probe constants that nothing then uses. This is read
  from code and tags, not seen in a running game (§14). A previewer that
  wants a usable picture there will have to deviate deliberately (e.g. draw
  with `static_probe` and the default-lighting constants of §3.4).
- **The definitions' field order for `Lbsp` +296…+315 is wrong** (§3.1); read
  those five values by offset.

## 12. Shader source map

The source tree was extracted from all 457 `material_shader` tags (materials
231, explicit 181, fx 27, decals 12, screen 6): 20,604 embedded entries, 662
distinct files (472 `.fx`, 190 `.fxh`), no path with two different contents
`[tag]`. Paths below are under `data\shaders\material_shaders\`. The MCC build
is the `pc` + `DX_VERSION == 11` branch of the source: the tags' compiled
blobs are DXBC and the `xenon` blobs are empty `[tag]
shaders\material_shaders\explicit_shaders.material_shader_bank`. Code that
exists only under `#if defined(xenon)` is dead in MCC.

**Material entry points** (index = element of the tag's entry-point blocks;
the list is `entry_point_enum`, 41 entries, and matches the engine table at
X 0x86E38700):

| Entry | Source | Pixel shader | Notes |
| --- | --- | --- | --- |
| 1 `albedo` | `include\entrypoints\albedo.fxh` | `albedo_default_ps` | 2 targets (§3.5). |
| 2–6, 9, 10, 34–36 per-pixel static | `include\entrypoints\static_lighting.fxh` | `<entry>_default_ps` → `CommonPerPixelLightingPS(…, LM_*)` | VS `static_per_pixel_<vt>_vs` takes the extra `s_lightmap_per_pixel` input. |
| 7, 11, 37 per-vertex static | same | `CommonPerVertexLightingPS` | VS fetches the vertex texture. |
| 8 `static_probe` | same | `static_probe_default_ps` | Constants only. |
| 13 `shadow_generate` | `include\entrypoints\shadow_generate.fxh` | none unless `REQUIRE_Z_PASS_PIXEL_SHADER` | The only position-only entry; also the z prepass. |
| 15 `active_camo` | `include\entrypoints\active_camo.fxh` | | |
| 21–23, 31–33 single pass | `include\entrypoints\single_pass_lighting.fxh` | | Per-vertex fog (§5). |
| 24 `single_pass_as_decal` | same | | |
| 25, 26 spotlight | `include\entrypoints\dynamic_lighting.fxh` | | |
| 27 `motion_blur` | `include\entrypoints\motion_blur.fxh` | | |

- Techniques are generated by `include\techniques.fxh` / `techniques_base.fxh`:
  `MAKE_TECHNIQUE(ep)` → `technique11 ep { pass _default { PS ep##_default_ps }
  pass <vt> { VS ep##_<vt>_vs } … }` for six source vertex types (world,
  rigid, skinned, rigid_boned, rigid_blendshaped, skinned_blendshaped); the
  tags hold 13 compiled vertex types per entry.
- A material supplies `struct s_shader_data`, `pixel_pre_lighting()` and
  `pixel_lighting()`. Feature defines seen: `DISABLE_VMF`, `DISABLE_SH`,
  `DISABLE_ANALYTIC_LIGHT`, `DISABLE_ATMOSPHERICS`, `DISABLE_EXPOSURE`,
  `DISABLE_SUN_CLAMP`, `DISABLE_SHARPEN_FALLOFF`, `DISABLE_SHADOW_FRUSTUM_POS`,
  `MATERIAL_CONTROLS_SHADOW_MASK_READOUT`, `FORCE_SINGLE_PASS`,
  `REQUIRE_SPOTLIGHT_TRANSPARENT`.
- 221 of the 457 tags, including every core world shader, compile entries
  1–11, 13 (VS only), 15, 21–25, 27, 31–37 `[tag]`.
- **Which shaders levels use** `[tag]` (all 5,180 `.material` tags under
  `environments\` and `levels\`, 196 distinct shaders): `srf_blinn` 792,
  `srf_constant` 612, `srf_blinn_reflection` 491, `srf_constant_vertalpha`
  155, `srf_blinn_selfillum` 147, `srf_blinn_clip` 141,
  `srf_ca_blinn_diffspec` 140, `srf_phong` 137, `srf_blinn_detail` 121,
  `srf_ca_blinn_diffspec_reflection` 119. Most variants are `#define X` +
  `#include "srf_blinn.fx"`.

**Explicit shaders.** The engine's explicit-shader number is the index into
`globals\rasterizer_globals.rasterizer_globals` → `explicit shaders` (242
elements, 47 empty) `[tag]`; the full list is in scratch
(`r1-h4/b/explicit_index.txt` for this session). Those a world frame uses:

| Index | Name | Source | Used by |
| --- | --- | --- | --- |
| 18 | `final_composite` (33 `_dof`, 74 `_zoom`) | `explicit_shaders\postprocess\final_composite*.fx*` | §7 |
| 5, 48, 159 / 11, 12, 34 / 9, 10, 66 | bloom bright pass / blurs / adds | `explicit_shaders\postprocess\…`, `copy\…` | §7 |
| 35 | `exposure_downsample` | `postprocess\` | §7 |
| 25 | `volume_fog` | `explicit_shaders\effects\volume_fog.fx` | §5 |
| 56 | `patchy_fog` | `explicit_shaders\effects\patchy_fog.fx` | §5 |
| 128 | `screen_atm_fog` | `explicit_shaders\postprocess\screen_atmospheric_fog.fx` | §5 |
| 209 | `volumetric_light_shafts` (via `globals\materials\light_shafts.material`) | `postprocess\volumetric_light_shafts.fx` | §5 |
| 53, 76–79, 84, 86, 87, 161 | `shadow_apply*` | `explicit_shaders\shadows\…` | object shadows → shadow mask |
| 162, 181, 182 | `poisson_shadow` 12 / 8 / 6 tap | same | floating sun shadow → mask red |
| 75 | `shadow_apply_clouds` | same | cloud shadows; **stub in MCC** (§4) |
| 144 | `shadow_single_pass_apply` | same | stage 12 |
| 116, 117 | `render_imposter`, `render_instance_imposter` | | stage 5 |
| 47, 70–73, 82, 203 | decorators | `explicit_shaders\decorators\…` | stage 5 |
| 97, 98, 154 | `ssao`, `ssao_downsample_depth`, `hdao` | `postprocess\` | compute passes are **stubs in MCC** (§7) |
| 186, 187, 204 | screen-space lights | | stage 13 |
| 212 / 211 | `fxaa` / `mlaa` | `postprocess\` | §7 |
| 118, 152 | `paint_constant_color`(`_at_depth`) | | clears |
| 239–241 | `d3d11_water_tess`, `d3d11_ripple_update`, `d3d11_ripple_render` | `explicit_shaders\water\…` | §8 |
| 121, 142 | `render_wet`, `planar_fog` | | **stubs in MCC** |

"Stub" = the DX11 path of the source returns a constant and the tag's
compiled pixel shader is a few hundred bytes (`hdao` ×6 452–524 B, `ssao`
compute 548 B, `render_wet` / `planar_fog` 488 B, `shadow_apply_clouds` 488 B,
against 3.7–5 KB for `final_composite`) `[tag]` `[source]`. MLAA, `edge` and
`character_lighting` are stubs by source only (blobs not measured).

Legacy `rasterizer\shaders\*.vertex_shader/.pixel_shader` pairs with no source
in the kit: 27, 57, 58, 69, 120, 122–127 (rain and splash particles, rain
sheet), 151, 153.

## 13. Halo 2 Anniversary multiplayer

No H2A-specific branch was seen in any function read this round. Checked:

- String search over all 114,844 strings of the MCC database for
  `groundhog`, `h2a`, `halo2a`, `anniversary`: only the title-name tables
  (`sub_140070570` M 0x140070570: title 4 = "Groundhog" / "Halo2A";
  `sub_14006FB00`, `sub_14006FB80`: `halo2a_campaign`, `halo2a_mapinfo`) and
  the TIFF "Software" tag `Groundhog` in a TIFF writer (M 0x140736260).
- The title getter `sub_1400DCE30` returns the constant 3 (Halo 4); none of
  its 9 callers is in the renderer's address range (0x140840000–0x140920000).
- The two predicates in `c_player_view::render` that could look like title
  checks are constants: `sub_14006FE00` returns 1, `sub_14006FE10` returns 0.

So this exe (source paths `c:\mcc\release\h4\…`) is the Halo 4 branch only;
H2A's differences would have to be read from its own build, which was not
opened. The one lineage hint is the `Groundhog` software tag.

## 14. Open questions

| # | Question | What was tried |
| --- | --- | --- |
| 1 | **What an un-lightmapped structure part really shows in MCC.** The rule (§2.4 step 1) sends `lighting policy` 0 to entry 17, which no kit material compiles, so nothing is drawn in the lighting pass. | Read the selection in both builds (identical) and `material_submit` (M 0x1408AB2F0 → `sub_1408CB630`: no fallback there; `sub_1408CBA40` not read); every sampled sbsp mesh has policy 0. Not checked: whether a load step rewrites the mesh policy; no running game was observed. |
| 2 | **What copies `scenario cluster data` into the sbsp clusters**, and the parts of the child merge not read: `PreprocessForMerge` / `PostprocessAfterMerge`, `CheckEquivalence`, the MCC body of `BlockMerge`, and whether the fix-up touches elements that were already in the root. | The merge itself is read (§10.5) and agrees with `m60_rescue` (root index 1 into a palette held by its first child). The cluster-data copy was not located; tags only show the mismatch between scenario and sbsp cluster values. |
| 3 | What atmosphere index −1 resolves to when no dumpling applies. | By the code (§5.1 step 4) palette entry 0 takes the remaining weight; 25 roots are in this state. Not cross-checked on a tag by simulation. |
| 4 | Which stencil state marks single-pass *materials* in the albedo pass, and where `IsSinglePass` / `IsNoFog` come from in the material. | Only the callers were read (`part_is_renderable_for_pass`, `render_instance_part`); `c_material::GetIsSinglePass` (M `sub_140881520`) not read. |
| 5 | The sky's entry point and depth state inside the object renderer. | Only `submit_and_render_sky` and the refresh-lighting branch were read; round 2 (objects). |
| 6 | Signedness of the `dxn` direction lightmap in MCC's texture creation. | Inferred from the shader using the values raw, like normal maps; the bitmap-format → DXGI mapping was not read. |
| 7 | Auto-exposure: the meter reads the bloom chain (`aux_mini`); origin of the literal 1.4938016 in the exposure scale. | Read in code and source; the literal (M 0x141B788D4) matches no curve default tried. |
| 8 | Who reads `Lbsp.clusters[]` (per-cluster per-vertex block / offset). | No reader on the draw path read; `SetupVertexLightmapCompressData` has five callers, all instance or object paths. Kit data: 1,554 of 1,555 cluster records are empty, so it does not arise. |
| 9 | "Dead in MCC" claims (cloud shadows, rain, splash ripples, planar fog, SSAO, underwater fog) | Rest on: no writer of the driving global, stub shaders, and a scan of immediate operands at the 79 `set_explicit_shaders` call sites — an indirect index would be missed, and two callers (`sub_1409CC650`, `sub_140EB4FA0`) did not decompile. |
| 10 | MCC equivalents not located: the BSP-connect builders for cluster cubemaps and decorators, and the `stli` light placement. | Read on 360 only (X 0x82DEDFC8, 0x82DEE300, 0x84AC46B0). |
| 11 | Patchy-fog per-sheet constants. | M 0x14090C310 does not decompile; X 0x82B335C8 not read. |
| 12 | Instance imposter thresholds and the instance-group builder. | Read on 360 only (X 0x8385C990); MCC not checked. |
| 13 | Prefab merge paths with no kit sample: recursion order, depth limit, mesh-limit skip; overrides other than the lightmapping policy. | Code only. Purpose of the `Lbsp +300` extra meshes unknown (3 BSPs). |
| 14 | Water: does the compiled shader match the source's clip-space reconstruction (no y flip)? | Source and engine constant read; blob not disassembled. |
| 15 | Retail MCC graphics options. | Only the tools exe was read; it has none. |
| 16 | Halo 2 Anniversary. | Not opened; no branch in this exe (§13). |

Hex-Rays rejects several MCC functions with "function frame is wrong"
(`c_player_view::render_fullscreen_shadow_buffer`,
`SetShaderConstantsForFloatingShadow`, `c_structure_renderer::render_cluster`,
`render_water`, `render_decorators`, `RenderDecals`, the structure z prepass,
`calculate_screen_fog_LUT_constants`, `structure_bsp_handle_external_references`,
`render_screen_shaders`, `gaussian_blur`). The bridge's decompile retry
re-created most of them; `render_cluster` (M 0x14088C290),
`render_screen_shaders` (M 0x14077F4E0), `gaussian_blur` (M 0x1408BEF80) and
the external-references wrapper were read from the 360 build or from
disassembly instead.

## Appendix: MCC functions named this round

123 functions were named in `halo4_tag_test.exe.i64` (`::` written `__`) and
the database saved. By area:

| Area | Address → name |
| --- | --- |
| Player view | 0x1408B63C0 `c_player_view__render` · 0x1408B7900 `…render_albedo` · 0x1408B8930 `…render_static_lighting` · 0x1408B8210 `…render_fullscreen_shadow_buffer` · 0x1408B55C0 `…apply_lightmap_shadows_to_single_pass` · 0x1408B8DB0 `…render_transparents` · 0x1408B5310 `…RenderFogVolumes` · 0x1408DECA0 `…RenderScreenspaceLights` · 0x1408BA170 `…setup_camera_fx_parameters` · 0x1408BA9E0 `…submit_frame_constants` |
| Structure | 0x14088BAD0 `c_structure_renderer__draw_visible_structure` · 0x14088B8F0 `…draw_one_io` · 0x14088C290 `…render_cluster` · 0x14088C6F0 `…render_cluster_mesh_part` · 0x14088D060 `…render_instance_part` · 0x14088CAC0 `…render_instance_mesh_part` · 0x14088C230 `…render_albedo` · 0x14088DA20 `…render_static_lighting` · 0x14088EAA0 `…render_z_prepass` · 0x14088CE80 `…render_instance_occlusion_boxes` · 0x1408FA170 `…render_decorators` · 0x14088AFE0 `…SetBspForStructureRendering` · 0x14088B120 `…SetPerBspLightmapConstants` · 0x14088AD70 `…SetAnalyticLightConstants` · 0x14088C0D0 `…get_lightmap_bsp_data` · 0x14088EAB0 `…reset_bsp_cached_data` · 0x14088ECB0 `update_cluster_instance_stream_and_determine_lighting_attributes` |
| Mesh / material | 0x1408CCA20 `render_mesh_part` · 0x1408CCBA0 `render_mesh_part_default` · 0x1408AB4B0 `render_submit_vertex_streams` · 0x1408AB2F0 `material_submit` · 0x1408CB840 `material_submit_data` · 0x140898900 `render_method_submit_data` · 0x1408CBBD0 `submit_engine_texture` · 0x1408CC4A0 `part_is_renderable` · 0x1408CC550 `part_is_renderable_for_pass` · 0x1408CD7B0 `render_mesh_submit_compression` · 0x1408CDAB0 `render_mesh_submit_rigid_matrix` · 0x1408CE100 `select_mesh_entry_point_for_pass` (named earlier) |
| Lighting | 0x1408C3710 `c_lighting_interface__SetLightmapCompressionConstants` · 0x1408C38F0 `…SetLightmapSHConstants` · 0x1408C3DF0 `…set_lightmap_vmf_constants` · 0x1408C3B10 `…SetupVertexLightmapCompressData` · 0x1408C3E60 `…setup_default_lighting` · 0x1408C4A10 `…setup_structure_lighting_for_pass` · 0x140893420 `c_lightmap_shadows_view__SetShaderConstantsForFloatingShadow` · 0x140895500 `…render_floating_shadows` |
| Lightmap tags | 0x140178F70 `s_scenario_lightmap__GetLightmapBSP` · 0x140177F40 `…GetIsLightmapBspDataTagValid` · 0x140177F20 `…GetAreLightmapBitmapsPresent` · 0x1401790A0 `scenario_lightmap_find_bsp_handle` · 0x14018EF30 `scenario_structure_bsp_has_valid_lightmap_for_bsp_type` · 0x14018EDC0 `scenario_structure_bsp_get_lightmap_bsp_type` · 0x14018EDF0 `structure_bsp_get_render_geometry_or_lightmap_geometry` |
| Scenario merge | 0x1401B2440 `ScenarioLayerTree__LoadAndMerge` · 0x1401B2A90 `…MergeChildrenRecursive` · 0x1401B27C0 `…LoadHierarchy` · 0x14056D260 `ScenarioTagMerger__Merge` · 0x14056BB20 `…BlockMerge` |
| Prefab merge | 0x14015AD40 `structure_bsp_handle_external_references` · 0x140151AB0 `PrefabBuilder__AddExternalReferencesToBSP` · 0x1401553B0 `append_render_geo_to_render_geo` · 0x140154F40 `add_instance_to_clusters` · 0x140151730 `PrefabBuilder__AddEnvironmentObjectsToBSP` · 0x1402FE700 `structure_bsp_build_instance_groups` · 0x140159780 `structure_bsp_check_prefab_materials` · 0x140150000 / 0x140156C50 `c_structure_bsp_group_vtable__preprocess_tag` / `__postprocess_tag_on_sync` · 0x1400EF240 `group_preprocess_tag` |
| Objects / sky / decals / water | 0x1408F5040 `c_object_renderer__render_albedo` · 0x1408F7040 `…render_static_lighting` · 0x1408F50D0 `…render_albedo_decals` · 0x1408F7BC0 `…submit_and_render_sky` · 0x1408F0440 `c_transparency_renderer__RenderShadowedTransparents` · 0x14025EC50 `DecalManager__RenderDecals` · 0x1408A0010 `c_water_renderer__render_water` · 0x1408A2900 `c_imposter_renderer__render` |
| Atmosphere | 0x1408907E0 `c_atmosphere_fog_interface__sample_atmosphere` · 0x14090ABD0 `s_atmosphere_parameters__AccumFog` · 0x14090AE80 `…GenerateShaderFunctionTables` · 0x14090B4C0 `calculate_screen_fog_LUT_constants` · 0x14090BA90 `s_atmosphere_parameters__precalculate_runtime_constants` · 0x14090D980 `c_patchy_fog__render_patchy_fog` · 0x14090C310 `c_patchy_fog__evaluate_shader_constants` |
| Rasterizer / post | 0x140858950 `c_rasterizer_states__setup_and_clear_initial_targets` · 0x140858EB0 `…setup_targets_static_lighting` · 0x140858AD0 `…setup_render_target_globals_with_exposure` · 0x140858BF0 `…setup_states_for_pass` · 0x1408B2F80 `c_surface__set_all` · 0x1403DCD80 `c_surface__get_surface_accum_LDR` · 0x1408477B0 `c_rasterizer__clear` · 0x1408AA5F0 `c_rasterizer_shaders__set_explicit_shaders` · 0x1408DA310 `render_set_projection_into_global_shader_constants` · 0x1408C1E90 `c_render_surfaces_interface__initialize_surfaces` · 0x1408C0540 `c_screen_postprocess__postprocess_player_view` · 0x1408BF920 `…postprocess_bloom_buffer` · 0x1408BFCE0 `…postprocess_final_composite` · 0x1408BED10 `…downsample_generate` · 0x1408BD370 `…RenderLightShaftBuffer` · 0x1408BDB30 `…SetColorGradingParameters` · 0x1408BDE30 `…SetFilmicToneCurveParameters` |
| Camera fx | 0x140875C40 `c_camera_fx_values__update` · 0x140874D00 `choose_valid_parameter` · 0x140874480 `c_camera_fx_settings__postprocess` · 0x1408758E0 `…set_defaults` · 0x140874770 / 0x140874BE0 exposure / real `…calculate_new_value` · 0x1408B61E0 `c_camera_fx_values__get_illum_render_scale` |

MCC cbuffer ids used above: 0x18 `EngineBSPVS` · 0x1A `EngineModelVS` · 0x1C
`EngineMeshVS` · 0x1E `EngineViewPS` (camera matrix at vectors 0–3, exposure
pair at 7, 8, `ps_debug_ambient_intensity` at 16) · 0x1F `EngineBSPPS` · 0x22
`EngineModelLightingPS` · 0x24 `EngineMaterialPS` · 0x7B a second exposure
copy (unmatched) · 0x8B `EngineAtmosphere` · 0x8C
`EngineAtmosphereFlags` · 0x62 final-composite parameters · 0x69 / 0x68
screen-fog view transform / near depth · 0x72 fog function tables · 0x86 /
0x87 water · 0x9A water tessellation compute. Bool constants go through
`sub_1408C3B90(index, value)` (`EngineBSPBoolPS` 0–4).
