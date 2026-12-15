# Round 1 — Halo: Reach (MCC): how the level itself is drawn

Scope: everything in a world view that is not a placed object. Placed objects,
decorators, decal placement, lights and effects are listed where the level
feeds them and are left to round 2.

## 0. Sources and marks

| Mark | Meaning |
| --- | --- |
| `[read X:addr]` | decompiled in the Xbox 360 debug build `haloreach_tag_debug.xex` (full symbols) |
| `[read M:addr]` | decompiled in the MCC build `reach_tag_test.exe` (the target) |
| `[tag]` | seen in a kit tag under `~/Halo/haloreach_mcc/tags` (tag + field named) |
| `[hlsl]` | read in the kit's shader source (`hlsl_include` tags under `tags/shaders`, file named relative to that folder) |
| `[faux]` | read in `reach-tool_faux/source` (decompiled MCC `tool.exe`) |
| `[inferred]` | not read; reasoning given |

- A claim with only `X:` was **not** re-read in MCC. Where both are given the
  MCC function was decompiled and agrees unless a difference is stated.
- MCC functions were found through assert/PIX strings they share with the 360
  build, then named in the MCC database (list in the appendix).
- Field offsets quoted from the 360 build were matched to field names by
  summing field sizes in `definitions/haloreach_mcc/<group>.json`.
- Levels inspected: `levels\solo\m10\m10.scenario` (9 BSPs) and
  `levels\multi\forge_halo\forge_halo.scenario` (2 BSPs).
- `e_pass` numbers come from the code; three have names from asserts
  (`_pass_apply_static_lighting` = 2, `_pass_dynamic_lighting` = 5,
  `_pass_single_pass_lighting` = 6). The others are named here by use
  `[inferred]`: 0 albedo, 1 decal/default, 3 shadow generate, 4 shadow apply,
  8 active camo, 9/10 water, 11 z prepass.

## 1. Frame order for a world view

Top function: `c_player_view::render` `[read X:0x82729770, M:0x140834490]`.

### 1.1 Render targets

MCC surface table `g_surface_group_descriptions` `[read M:0x14205C640, 88-byte
entries, 104 surfaces; only 0–69 are statically initialised]`. Sizes are
screen-size divisors unless given in pixels. Formats are DXGI numbers as stored.

| MCC # | Name | Size | DXGI format | 360 # |
| --- | --- | --- | --- | --- |
| 1 | `_surface_display` | 1 | 28 R8G8B8A8_UNORM | 1 |
| 2 | `_surface_shadow_mask` | 1 | 28 | 2 |
| 3 | `_surface_shadow_hq` | 1600² | 45 D24_UNORM_S8_UINT | (MCC only) |
| 4–7 | `_surface_shadow_0..3` | 800², 512², 256², 128² | 45 | 3–6 |
| 9 | `_surface_depth_stencil` | 1 | 20 D32_FLOAT_S8X24_UINT | 8 |
| 10 | `_surface_depth_stencil_read_only` | 1 | 20 | (MCC only) |
| 15 | `_surface_accum_LDR` | 1 | none in the table; two format specialisations, 10 R16G16B16A16_FLOAT and 26 R11G11B10_FLOAT `[read M:0x140849480]` | 26 |
| 16 | `_surface_albedo` | 1 | 28 | 27 |
| 17 | `_surface_normal` | 1 | 24 R10G10B10A2_UNORM | 28 |
| 18 | `_surface_accum_resolve_camo` | 1 | specialised like 15 | 31 |
| 20 | `_surface_accum_LDR_temp` | ½ | specialised | 37 |
| 22, 23, 24 | `_surface_aux_bloom`, `_aux_bloom_tmp`, `_aux_star` | ¼ | 10 | 41, –, 42 |
| 25, 26, 27 | `_surface_aux_small`, `_tiny`, `_mini` | ¼, 1/16, 1/64 | 10 | 43, 44, 45 |
| 29 | `_surface_exposure_input` | 18×11 | 10 | (MCC only) |
| 30–45 | `_surface_aux_exposure_0..15` | 1×1 | 10 | 47–54 (8 only) |
| 50, 51 | `_surface_aux_depth_of_field_high_rez(2)` | ½ | 28 | 56 |
| 52 | `_surface_distortion` | ½ | 35 R16G16_UNORM | 58 |
| 56, 57 | `_surface_aux_water_interaction_height/slope` | 512² | 34 / 28 | 62, 63 |
| 68 | `_surface_rain_occlusion` | set at run time | 45 | 81 |
| 69 | `_surface_atmosphere_fog_table_buffer` | 256² | 10 | 86 |

- 360 table `[read X:0x852025e8, 80-byte entries, 97 surfaces]` also names
  `_surface_single_pass_result` (30), `_surface_patchy_fog_buffer0/1` (87, 88,
  ¼), and `_surface_ssao*` (89–96). MCC entries past 69 are filled at run time
  and were not read.
- What each holds:
  - albedo: rgb albedo, a specular mask `[hlsl templated/entry_points: albedo_pixel]`.
  - normal: world normal·0.5+0.5, a = specular type `[hlsl same]`.
  - accum_LDR: the lit scene. Every lit shader writes `colour * g_exposure.r`
    and scales alpha by `g_exposure.w`; "WE DON'T SUPPORT AN HDR CHANNEL
    ANYMORE" `[hlsl shared/render_target]`.
  - shadow_mask: r/a = dynamic (object) shadow terms, cleared to
    `0xFFFF8080` `[read X:0x82667168]`.
- Which accum_LDR specialisation is live was not read (open question 1).

### 1.2 Stages

Functions are `c_player_view::` members unless qualified. MCC inlines several
of them into `render`; "inl." marks those.

| # | Stage | Function (X / M) | Targets (360 names) | What happens |
| --- | --- | --- | --- | --- |
| 0 | Setup | `compute_atmosphere_values_from_camera` X:0x8272adc8 (M inl.); `setup_camera_fx_parameters` X:0x8272ae78 / M:0x140838800; `setup_dynamic_light_list`; `c_water_renderer::setup_for_frame`; `submit_atmospheric_fog_constants(0)` X:0x8272b9a8; `c_decal_system::submit_all` | — | Atmosphere sampled for the camera's cluster (§5). Exposure computed (§7). Screen effects sampled |
| 1 | Clear | `c_rasterizer_states::setup_and_clear_initial_targets` X:0x82666068 | depth + albedo + normal | Clear to `g_game_clear_color`, depth 1.0 |
| 2 | First person + z prepass | `render_first_person_pass(11)`; `render_z_prepass` X:0x8272b9d8 (M inl.) → `c_structure_renderer::render_z_prepass` X:0x826ec5c8 / M:0x14080CBA0 | depth (+ accum, normal bound; colour writes off) | Structure then objects (objects first in a cinematic). Structure uses entry point `shadow_generate` and skips transparent render methods `[read X:0x826ed1b8]` |
| 3 | Camera-space cubemaps | `c_camera_space_cubemaps::udpate_cubemaps` | — | Round 2 |
| 4 | Single-pass lighting | `render_single_pass_lighting` X:0x8272d250 (M inl.) | depth + accum_LDR + normal | Forward-lit things, in order: decorators (`c_structure_renderer::render_decorators` X:0x8275ca08 / M:0x140831790); imposters (`c_imposter_renderer::render(…, 6)` X:0x8278d1b0 / M:0x1408137D0: instance imposters, object imposters, bbsquads); objects single-pass; **sky mode 0**; structure single-pass (`c_structure_renderer::render_single_pass_lighting` X:0x826ec688 / M:0x14080BD50) |
| 5 | Albedo | `render_albedo` X:0x8272bb20 / M:0x140835880 | depth + albedo + normal | First person; structure albedo (X:0x826ec618 / M:0x14080A6B0; structure first unless a cinematic); objects albedo; **sky mode 1**; occlusion-query boxes for instances, objects, water (colour writes off); albedo decals (`render_albedo_decals` X:0x8272c638: object decals, then `c_decal_system::render_all(0)`); depth resolve; `c_rasterizer::end_albedo` X:0x82662d50 |
| 6 | Occlusion + sync | `submit_occlusion_tests` | — | |
| 7 | Shadow mask | `render_fullscreen_shadow_buffer` X:0x8272dbe0 / M:0x1408365F0 | shadow_mask | Object shadows (`c_lightmap_shadows_view::render` X:0x82734530); **SSAO** (`c_render_ssao::render_ssao` X:0x8278f410, definition = scenario `global ssao`); rain occlusion map and splash ripples. If nothing wrote, a white texture stands in for the mask |
| 8 | Shadow onto single-pass result | `apply_lightmap_shadows_to_single_pass` X:0x8272e018 (M inl.) | accum_LDR | Full-screen explicit shader 144 (`shadow_single_pass_apply` `[tag globals/rasterizer_globals]`) |
| 9 | Static lighting | `render_static_lighting` X:0x8272d820 / M:0x140837360 | depth + accum_LDR | Effects pass 0; objects static lighting; structure static lighting (X:0x826ecac8 / M:0x14080BE40); **sky mode 2**; `c_decal_system::render_all(1)`. Opaque shaders read albedo and normal back from stage 5 `[hlsl entry_points: get_albedo_and_normal]` |
| 10 | Dynamic lights | `render_screen_shaders(…, 2, …)`; `c_lights_view::render` M:0x14082CBF0 | accum_LDR | Screen-space ("cheap") lights from the draw list; structure re-drawn per light with pass 5 (`c_structure_renderer::render_lights` X:0x826ecbe8). Round 2 |
| 11 | Water | `c_water_renderer::animate_water_ripples`; cheap-particle and shield updates; `c_water_renderer::render_water` X:0x82780670 / M:0x140810560 | accum_LDR | Scene colour resolved to `accum_resolve_camo` as the refraction texture, then tessellation and shading (§8) |
| 12 | Fog | `render_screen_space_fogs` X:0x8272b730 (M inl.) → `c_atmosphere_fog_interface::render_screen_atm_fog` X:0x82722c30 / M:0x140803BA0; `c_planar_fog_render::render` X:0x82789f50; `queue_patchy_fog`; `queue_rain_sheet` (X only) | fog table, then accum_LDR | Screen-space atmosphere over the opaque scene (§5); planar fogs; patchy fog and rain sheet are queued as transparent elements |
| 13 | Transparents | `render_transparents` X:0x8272e838 / M:0x1408376E0 | accum_LDR | Atmosphere constants for per-vertex fog; **sky mode 3** (attachments + transparents); implicit geometry; effects pass 1; `c_transparency_renderer::sort` and `render` (structure transparent parts and patchy fog are in this list) |
| 14 | Particles, rain | `s_cheap_particle_system::render`; `render_rain` X:0x8272eb40 | accum_LDR | |
| 15 | Distortion | `game_engine_render`; `distortion_generate`; `apply_distortions` | distortion | |
| 16 | Lens flares | `render_first_person_static_lighting(1)`; `render_lens_flares` X:0x8272ea78 (`lens_flares_render`) | accum_LDR | Flares use occlusion-query results |
| 17 | Postprocess | `postprocess_window` X:0x8272f2d0 → `c_screen_postprocess::postprocess_player_view` X:0x82696c48 / M:0x1408428C0 | bloom chain, display | Bloom, exposure measure, final composite (§7) |
| 18 | 2D | `render_2d_game_elements` X:0x8272f628 | display | HUD, UI |

- Stage 4 before stage 5 is real: the forward-lit pass draws into the accum
  target first, and the albedo/static passes follow `[read X, M]`.
- Sky draws in four stages through the object renderer
  (`c_object_renderer::submit_and_render_sky(mode, …)` `[read X:0x82741858,
  M:0x1408856C0]`): mode 0 = single-pass lighting (after
  `adjust_sky_object_position`), 1 = albedo, 2 = static lighting,
  3 = attachments + transparents. Which entry points the sky's shaders have
  decides which mode actually draws it.

### 1.3 MCC differences found

| Difference | Evidence |
| --- | --- |
| Dynamic-light pass picks entry points 24/25 (`dynamic_light_hq_shadows`, `dynamic_light_cinematic_hq_shadows`) when globals `high_quality_shadows` and `high_quality_shadow_filter` are both set; both default to 1 | `[read M:0x14084C910; globals at M:0x14204DA48/49, named by the console-variable table at M:0x14201D0A0]` |
| Tessellation renderer render call is an empty function | `[read M:0x140834490: nullsub_329]` |
| `queue_rain_sheet` is absent from the frame; rain draws under a `render_rain` scope gated by a byte flag | `[read M:0x140834490]` |
| First-person single pass only runs behind two byte flags | `[read M:0x140834490]` |
| Per-vertex lightmap data is bound as a vertex-shader buffer at slot 17, not as a vertex stream | `[read M:0x14080CF80, M:0x1408480C0 asserts "slot >= k_number_of_vertex_textures"]`, `[hlsl]` `ByteAddressBuffer per_vertex_lightprobe_buffer` |
| Lightmap textures bind to pixel texture slots 22/23 with sampler state 14 (360: samplers 13/14) | `[read M:0x140818970]` |
| Shader constants are addressed as `(cbuffer index << 16) \| vec4 register` | `[read M:0x14083C6F0]`; ids in the appendix |
| Surface enum renumbered; extra `shadow_hq`, `exposure_input`, 16 exposure levels | §1.1 |
| One extra call between first-person lighting and lens flares (`sub_1408693A0(view, 1, 1)`) | `[read M]`; not identified |

## 2. Structure BSP geometry

### 2.1 Which render geometry is drawn

`scenario_structure_bsp_get_render_geometry` `[read X:0x82f5e908,
M:0x14016D710]`:

- If the BSP has a **valid lightmap**, the geometry drawn is the
  `scenario_lightmap_bsp_data` tag's `imported geometry` (Lbsp+120), not the
  sbsp's own render geometry (sbsp+1100 in MCC).
- Valid means `[read X:0x82f5ea00]`: Lbsp `structure BSP import checksum` equals
  the sbsp's, the two geometries have the same mesh count, and either both
  lightmap bitmap references are set or `bsp per-vertex run-time data` is not
  empty.
- The kit agrees `[tag]`: the Lbsp copy of m10_040 cluster mesh 161 has 16453
  raw vertices with real `lightmap texcoord` values; the sbsp copy has 13686
  with texcoord 0,0. Cluster mesh indices, part lists and instance mesh
  indices index the Lbsp copy when it is in use.
- Cached per BSP by `c_structure_renderer::reset_bsp_cached_data`
  `[read X:0x826eba48, M:0x14080CBF0]`.

### 2.2 Submission

Each pass builds a handler and runs
`s_visible_structure_part_iterator<…>::iterate_all_parts(reject_mask)`
`[read X:0x826f7018]`. For each visible cluster, in list order:

1. On a new BSP, in the lighting passes (2 and 6):
   `render_method_submit_set_bsp` binds that BSP's lightmap textures (§3)
   `[read X:0x826f8ec0]`.
2. Every visible **instance** attached to this cluster: the instance's mesh
   (`mesh_index`), every part.
3. The **cluster** mesh (`clusters[].mesh index`), every part.

There is no sort by shader; order is visibility-list order, part order within
a mesh. Parts whose `part flags` intersect the pass's reject mask are skipped,
and a part's `specialized render` must equal the pass's (0 = none for all
structure passes).

| Pass | Handler | Reject mask | Meaning |
| --- | --- | --- | --- |
| albedo (0) | `s_render_structure_albedo_and_submit_transparents` | 0x200 | skip `cannot render two pass`; `transparent` parts are queued, not drawn |
| single-pass (6) | `s_render_type_single_pass` | 0x180 | skip `transparent`, `cannot render single pass render` |
| static lighting (2) | `s_render_structure_two_pass<s_setup_lighting>` | 0x300 | skip `transparent`, `cannot render two pass` |
| dynamic lights (5) | `s_render_structure_cached<s_setup_shader_data>` | 0x100 | skip `transparent` |
| shadow generate (3) | `s_render_structure_cached<s_setup_default>` | 0x100 | skip `transparent` |

`[read X:0x826ec618, 0x826ec688, 0x826ecac8, 0x826ecbe8, 0x826ecc88]`. Part
flag bits `[tag]`: 0 is water surface, 1 per vertex lightmap part, 3 subparts
has uberlights info, 7 cannot render single pass render, 8 transparent,
9 cannot render two pass. In the static pass a cluster part is also skipped
when debug toggles `render_per_vertex_lit_enviroment` /
`render_per_pixel_lit_enviroment` are off.

A part draws through `render_mesh_part` → `render_mesh_part_default`
`[read X:0x82676fd0, 0x826754d8; M:0x14084B960]`: cull mode from the render
method, `render_method_submit(method, vertex type, PRT type, entry point)`,
then one indexed draw of the part's `index start`/`index count` (or one per
subpart when the part has `subparts has uberlights info`, each with its own
`analytical light index` `[read X:0x826edd20, M:0x14080ABF0]`). Water-surface
parts never go through this path (assert).

### 2.3 Two-pass or single-pass

Reach lights opaque structure two ways `[read X]`:

- **Two-pass**: albedo pass, then static lighting pass reading albedo/normal.
- **Single-pass**: one forward pass with a `single_pass_*` entry point.

| Thing | Rule | Evidence |
| --- | --- | --- |
| Part with `cannot render two pass` | always single-pass | X:0x826f08d8 |
| Part with `cannot render single pass render` | always two-pass | X:0x826f9820, 0x826f9888 |
| Cluster parts otherwise | single-pass only when `c_performance_throttles::is_single_pass_rendering_only()`; else two-pass | X:0x826f0968, 0x826f9888 |
| Instance parts otherwise | single-pass when the visible instance is flagged for it, else two-pass | X:0x826eff78 |
| Instance flag | set when `is_single_pass_rendering_only()`, or when all hold: distance² ≥ (`g_min_single_pass_rendering_distance` + `world bounding sphere radius`)²; distance² > the per-instance single-pass distance table (`get_single_pass_render_distance`); distance² > instance `single pass render distance`; no decal on the instance; instance not in `scenario_instance_bit_vector` | X:0x826f0660 |

The two paths use the same lighting inputs, so a previewer can take one path
for everything `[inferred from the shared setup code X:0x826f0b90 and the
macro-renamed shader bodies in [hlsl] entry_points]`. Loose tags have
`single pass render distance` = 0 on every instance `[tag]`.

### 2.4 Entry point per part

`select_mesh_entry_point_for_pass(mesh, pass, lightmap_availability,
lighting_policy_modifier)` `[read X:0x82676a28, M:0x14084C910]`. Entry-point
indices are the rmdf's `entry_points[]/entry point` option order `[tag
shaders/shader.render_method_definition]`.

| Pass | Condition | Entry point |
| --- | --- | --- |
| 0 albedo | — | 1 `albedo` |
| 1 | — | 0 `default` |
| 2 static | `render_lightmap_debug_mode` > 0 | 13 `lightmap_debug_mode` |
| 2 static | lightmap available, modifier = per pixel (1) | 3 `static_per_pixel` |
| 2 static | lightmap available, modifier = per vertex (2) | 4 `static_per_vertex` |
| 2 static | lightmap available, modifier = 0 (single probe) | 5 `static_sh` |
| 2 static | no lightmap, mesh `lighting policy` = 0 | 14 `vertex color lighting` |
| 2 static | no lightmap, policy = 1 | 5 `static_sh` (22 `imposter_static_lighting_sh` while capturing imposters) |
| 2 static | no lightmap, policy = 2 | 6 `static_prt_ambient`; 5 if `g_disable_prt` (23 / 22 while capturing) |
| 3, 11 shadow generate, z prepass | — | 10 `shadow_generate` |
| 4 | — | 11 `shadow_apply` |
| 5 dynamic light | — | 9 `dynamic_light`; 17 `dynamic_light_cinematic` in a cinematic or when forced; MCC: 24 / 25 with hq shadows (§1.3) |
| 6 single-pass | debug mode | 13 |
| 6 single-pass | lightmap available: per pixel / per vertex / probe | 18 `single_pass_per_pixel` / 19 `single_pass_per_vertex` / 20 `single_pass_single_probe` |
| 6 single-pass | no lightmap, policy 0 / 1 / 2 | 14 / 20 / 21 `single_pass_single_probe_ambient` |
| 8 / 9 / 10 | — | 12 `active_camo` / 15 `water tessellation` / 16 `water shading` |

Mesh `lighting policy` is a tool-computed byte (vertex colour → 0, PRT ambient
→ 2, else 1 `[faux geometry_definitions.cpp:801-821]`); it is 0 on every mesh
in loose tags `[tag]`.

### 2.5 Lightmap availability and policy modifier

**Clusters** — `c_structure_renderer::determine_cluster_lighting_attributes`
`[read X:0x826ee3c0, M inl. in 0x14080ABF0]`. Available when the pass is 2 or
6, `render_default_lighting` is off, the part's material is not a
`shader_foliage` (group `rmfl`), and the BSP has Lbsp data. Then modifier = per
vertex if the part has `per vertex lightmap part`, else per pixel.

**Instances** — `update_cluster_instance_stream_and_determine_lighting_attributes`
`[read X:0x826f0d78, M:0x14080CF80]`, reading Lbsp `instances[instance]`:

| Test, in order | Result |
| --- | --- |
| `pervertex block index` valid and its run-time record has a vertex buffer | per vertex (2): bind the buffer, set `per_vertex_lighting_offset` = (0, half→float(`hdr scale`)) |
| else `probe block index` valid | single probe (0), still "available": `probes[i].vmf terms[16]` (halfs) → the four lighting constants |
| else render geometry `per_instance_lightmap_texcoords_vertex_buffer[instance]` valid | per pixel (1): bind that stride-4 buffer as the lightmap-UV stream |
| none / no Lbsp / default lighting forced | not available: default structure lighting (§3.7) |

In each available case a non-zero `analytical light index` selects the
analytical light (§3.6). Debug toggles can reject a path
(`render_per_vertex_lit_enviroment`, `render_per_pixel_lit_enviroment`,
`render_single_probe_lit_enviroment`) `[read X:0x826f0b90]`.

### 2.6 Vertex types and streams

- Cluster meshes are `world`; instance meshes are `rigid` `[tag]` (m10_040:
  6 world, 159 rigid; forge_halo: 11 / 126).
- Both use the same input `{float4 position; float2 texcoord; float3 normal;
  float3 tangent}`; `position.w` carries the binormal sign `[hlsl
  hlsl_vertex_types, templated/deform]`.
- `deform_world`: no decompression, identity transform. `deform_rigid`:
  position and UV decompression from the instance definition's compression
  info (`render_mesh_submit_compression`), then `Nodes[0]` = the instance's
  4×3 matrix (`render_mesh_submit_rigid_matrix`) `[read X:0x826f0b20,
  0x826f0d30]`, `[hlsl]`.
- Streams `[read X:0x826754d8]`: stream 0 = `vertex buffer indices[0]`. In
  passes 2/6, for entry points 3, 18, 14, 13 a second stream =
  `vertex buffer indices[2]` if set, else `[1]`. `vertex buffer indices[3]`,
  when set, is bound too (PRT; `float prt_c0_c3 : BLENDWEIGHT1` `[hlsl]`).
- Lightmap UV: `float2 texcoord : TEXCOORD1` `[hlsl static_per_pixel_vs]`.
  Clusters take it from the mesh's second buffer; per-pixel instances from the
  per-instance buffer (§2.5).
- Per-vertex lighting: 6 bytes per vertex, fetched by `SV_VertexID` (§3.4).

### 2.7 Transparent structure parts

`[read X:0x826efbb0, 0x826ef928, 0x826ecd40, 0x826ece40]`

- In the albedo pass a part with `transparent` is added to
  `c_transparency_renderer` with the render method's sort layer and, when
  `transparent sorting index` is set, the plane and point from render geometry
  block +28 (48-byte elements: plane, position, radius). Instance parts
  transform that plane by the instance matrix; without an index the instance
  position is used.
- They draw in stage 13 through
  `c_structure_renderer::render_transparent_cluster_mesh_part` /
  `…_instance_mesh_part`, as **pass 2** with the full lighting setup of §2.5
  and the cluster's cubemap. So a transparent part uses its
  `static_*` entry point, alpha-blended, with per-vertex atmosphere (§5).
- m10_040 has 1 part of `part type` 4, forge_halo 13; type-4 parts are the
  only ones with a sorting index `[tag]`.

### 2.8 Instances: fade and imposters

- Per visible instance `[read X:0x82eea678, 0x82eeaca0, 0x82e84368]`:
  `alpha = saturate((D·s − dist) / (min(0.15·D·s, 3.0) + 0.0001))`, D =
  `imposter transition complete distance`, s = the view's LOD scale, dist =
  camera to `world bounding sphere center`.
  - alpha > 0: the instance draws, stippled by `255·alpha`
    (`rasterizer_stipple_set_fade_byte`).
  - alpha < 1 and the sbsp has an `instance imposters` tag: an imposter is
    added with the same alpha.
- Whole groups `[read X:0x82eebb10, 0x82eead68]`: an instance group draws as
  one imposter group when `dist > maximum imposter distance · s + minimum
  centrifugal distance from group center` and the sbsp has an imposter tag.
- D is recomputed when empty `[read X:0x83343f48]`: policy `never` (5) →
  `max(10, 400·radius)`; otherwise, if D < 0.0001, `1.5 + 2·radius·788.13/70`.
  Loose tags already carry non-zero D on every instance `[tag]`.
- Imposters draw in stage 4 with explicit shader 117
  (`render_instance_imposter`), vertex type 26 `structure_instance_imposter`,
  two variants selected by an imposter flag bit: entry 0 = polygon, entry 1 =
  atlas card (binds the imposter tag's atlas) `[read X:0x8278b7e8]`,
  `[hlsl explicit/render_instance_imposter]`. Geometry comes from the
  `instance_imposter_definition` tag (`instances[]`: mesh index + subpart).
- Instance `flags` `[tag]`: not in lightprobes, render only, does not block aoe
  damage, collidable, decal spacing, rain blocker, vertical rain sheet, outside
  map, seam colliding, (mostly) planar. None was seen to change the opaque
  draw path in the functions read; `rain blocker` and `vertical rain sheet`
  have their own draw functions
  (`render_rain_occluder_instance_mesh_part`,
  `render_vertical_rain_sheet_mesh_part`, names only).

### 2.9 Per-cluster selection that changes what is drawn

| What | Engine reads | Loose-tag source |
| --- | --- | --- |
| Sky drawn | zone-set PVS `attached sky indices` / `visible sky indices` (§4) | present in the scenario `[tag]` |
| Atmosphere | sbsp `clusters[].atmosphere index` of the camera's cluster (§5) | -1 in loose sbsps; real value in scenario `scenario cluster data` |
| Camera fx | sbsp `clusters[].camera fx index` of the camera's cluster (§7) | 0 in loose sbsps; same |
| Weather | sbsp `clusters[].weather index` | same |
| Cubemap | sbsp `clusters[].cluster cubemaps[0]/cubemap bitmap index` (§9) | empty in loose sbsps |

`structure_bsp_connect_to_scenario_resources_unlocked` `[read X:0x82fec0a8]`
copies scenario `scenario cluster data[bsp]` into the sbsp clusters when a tag
build loads the BSP: `atmospheric properties[i]/type` → `atmosphere index`,
`camera fx properties[i]/type` → `camera fx index`, weather likewise,
acoustics likewise. Cluster i maps to entry i, or to the nearest stored
cluster centroid when the BSP checksum no longer matches. A previewer must do
this copy itself.

## 3. Lightmaps

### 3.1 Tag graph

| Hop | Field | Evidence |
| --- | --- | --- |
| scenario → `scenario_lightmap` (`sLdT`) | `new lightmaps` (e.g. `m10_faux_lightmap`) | `[tag]`; engine reads the tag index at scenario+1856 (X) / +1812 (M) `[read X:0x826eba48, M:0x14080CBF0]` |
| `sLdT` → `scenario_lightmap_bsp_data` (`Lbsp`) | `lightmap BSP references[bsp]/lightmap bsp data reference`, one per scenario `structure bsps[]` in order | `[tag]`; `[read X:0x82f60538, M:0x140155990]` (32-byte elements, reference first) |
| `Lbsp` → bitmaps | `light direction texture reference`, `light intensity texture reference` | `[tag]`; `[read X:0x826daa68, M:0x140818970]` |
| scenario → `scenario_structure_lighting_info` (`stli`) | `structure bsps[i]/structure lighting_info` | `[tag]`; holds light definitions and instances (round 2) and per-instance imposter infos |

No per-zone-set lightmaps: scenario `lighting zone sets` = 0 in both levels
`[tag]`.

### 3.2 Per-pixel textures and constants

`render_method_submit_set_bsp(bsp)` `[read X:0x826daa68, M:0x140818970]`, called
once per BSP change:

| Lbsp field | 360 sampler | MCC | HLSL name |
| --- | --- | --- | --- |
| `light direction texture reference` | 13 | texture slot 22 | `lightprobe_dir_and_bandwidth_ps` |
| `light intensity texture reference` | 14 | texture slot 23 | `lightprobe_hdr_color_ps` |
| `perpixel compression scalar` | PS c74.x | cbuffer 0x56 register 12 | `p_lightmap_compress_constant_0.x` |

Clamp addressing; filter mode 7 (1 = point when `lightmap_pointsample`). Each
bitmap tag must hold at most one image (assert).

| Bitmap (as shipped) | Type | Format | Size | Mips |
| --- | --- | --- | --- | --- |
| `*_dualvmf_pixel_direction_dxtn` | 2D | `dxn_mono_alpha` | 1024² on 8 m10 BSPs, 1792² forge_halo, 512² forge_halo_shared | 0 |
| `*_dualvmf_pixel_intensity_dxt5` | array, 3 layers | `dxt5` | same as its pair | 0 |

`[tag]`. One atlas per BSP: `lightprobe texture array index` is only ever 0 or
-1. m10_000 (`per vertex only lightmap`) has no bitmaps.

### 3.3 Decode (per pixel)

`[hlsl templated/lightmap_sampling: sample_lightprobe_texture →
normalvmfTextureFetch + DecompressVMF]`

```
mask   = sample2D(lightprobe_dir_and_bandwidth_ps, uv)          // DXN: mono, alpha
tex[i] = lightprobe_hdr_color_ps.Sample(float3(uv, i)), i = 0..2
dir        = float3(tex[0].a, tex[1].a, tex[2].a) * 2 - 1
vmf[1].a   = length(dir)            // lobe bandwidth
vmf[0].rgb = dir / vmf[1].a         // lobe-0 direction
vmf[0].a   = mask.a                 // analytical (sun) visibility
fIntensity = exp(-6.238325 * mask.r)
vmf[1].rgb = (tex[0].rgb + tex[1].rgb*2 - 1) * p_lightmap_compress_constant_0.x * fIntensity   // lobe-0 colour
vmf[3].rgb =  tex[2].rgb                    * p_lightmap_compress_constant_0.x * fIntensity   // lobe-1 (ambient) colour
vmf[2] = (0,0,0,1) ; vmf[3].a = 0
```

No sRGB, no RGBE. Despite the names, the "direction" bitmap holds the
intensity exponent and sun visibility, and the "intensity" array holds colours
in rgb and the direction in the three alpha channels.

Dual vMF to light `[hlsl shared/spherical_harmonics: dual_vmf_diffuse]`:

```
vmf_diffuse = g_sample_vmf_diffuse.SampleLevel((dot(vmf[0].rgb, N)*0.5+0.5, vmf[1].a)).a
diffuse     = (vmf_diffuse * vmf[1].rgb + 0.25 * vmf[3].rgb) / pi
```

`g_sample_vmf_diffuse` = `rasterizer\diffusetable` (128², a8r8g8b8) `[tag]`.
The specular area term uses `rasterizer\diffuse_power_specular\diffuse_power`
(`dual_vmf_diffuse_specular` in `templated/materials/diffuse_specular`).

### 3.4 Per-vertex lighting

- Engine `[read X:0x826edd20, 0x826f0d78; M:0x14080ABF0, 0x14080CF80]`:
  - Cluster: Lbsp `clusters[c]/pervertex block index` → `bsp per-vertex
    run-time data[i]` (vertex buffer index, half `hdr scale`); constant
    `per_vertex_lighting_offset` (VS c247; MCC cbuffer 0x52 register 5) =
    (`clusters[c]/pervertex block offset`, hdr scale, 0, 0).
  - Instance: same with offset 0.
  - Buffer comes from the Lbsp's own geometry; declared stride 4.
- Shader `[hlsl templated/lightmap_sampling: fetch_stream,
  decompress_per_vertex_lighting_data]`: 6 bytes per vertex at byte
  `6·(SV_VertexID − offset.x)`:

| Bits | Meaning |
| --- | --- |
| B0 0–6 | index into `g_direction_lut` (`rasterizer\direction_lut_1002`, 92×1 signed 16-bit) → lobe-0 direction |
| B0 7, B1 0 | analytical mask, 2 bits: `vmf[0].w = (m/3)²` |
| B1 1–5, B1 6–B2 2, B2 3–7 | ambient colour r, g, b (5 bits each): `vmf[3].rgb = (c/31)² · offset.y` |
| B3, B4, B5 | lobe-0 colour: `vmf[1].rgb = (c/255)² · offset.y` |

  `vmf[1].w = 1`; `static_per_vertex_vs` then sets `vmf[2] = (normal, 1)`.
- Tool packing matches bit for bit `[faux scenario_lightmap_definitions.cpp:
  81-138, postprocess_per_vertex_lightmap_data]`: from each `converted
  lightprobe` (9 shorts p0..p8): dword = `(p0 & 0x7F) | c7<<7 | c4<<9 | c5<<14
  | c6<<19 | c1<<24`, word = `c2 | c3<<8`, with `c1..3 = sqrt(p/65535)·255`,
  `c4..6 = sqrt(p/65535)·31`, `c7 = sqrt(p7/65535)·3`; p8 is not packed. The
  run-time record gets the buffer index and `real_to_half(vertex buffer hdr
  scale)`.

### 3.5 Records

| Lbsp block (offset) | Element | Fields `[tag]` |
| --- | --- | --- |
| `bsp per-vertex data` (+60) | 28 bytes | `full lightprobe data[]`, `converted lightprobe[]` (9 shorts), `vertex buffer hdr scale` |
| `bsp per-vertex run-time data` (+72) | 4 bytes | vertex buffer index, half hdr scale (engine-read layout) |
| `clusters` (+84) | 8 bytes | `lightprobe texture array index`, `pervertex block index`, `pervertex block offset` |
| `instances` (+96) | 12 bytes | `lightprobe texture array index`, `pervertex block index`, `probe block index`, `analytical light index` |
| `probes` (+108) | 36 bytes | `vmf terms[16]` halfs + `analytical light index` |
| `imported geometry` (+120) | render geometry | meshes, `per_instance_lightmap_texcoords`, raw vertices |

Offsets are the 360 ones the engine reads `[read X]`. `vmf terms[16]` = the
four lighting vectors in §3.3 order: PS c1–c4 / VS c240–c243 (MCC cbuffers
0x55 / 0x50, registers 0–3) `[read X:0x826dd8d0, M:0x14087E6C0]`.

Stored probes for objects (round 2): Lbsp `airprobes`, `scenery probes`,
`device machine probes`; scenario `airprobes`; sbsp `object fake lightprobes`.

### 3.6 Sun / analytical light

- `c_lighting_interface::get_lightmap_analytical_light(index)` `[read
  X:0x826df298, M:0x14087D370]`:
  - `0xFFBEEF00 | sky`: the scenario sky's light
    (`get_0th_scenario_sky_light` `[read X:0x826df4f8]`): scenario
    `skies[sky mod count]/sky` (scenery) → model → render_model `sun`
    (direction xyz, intensity rgb). Directional.
  - 0: no analytical light. Instance records with 0 make no call at all; a
    probe with 0 zeroes its sun-visibility term (`vmf[0].a`) instead
    `[read X:0x826f0d78]`.
  - other values: an "uber light" from `stli` (`generic light definitions` /
    `generic light instances`); definition type 1 = positional, 2 =
    directional. Colour is de-gamma'd and scaled by intensity.
- `set_lightmap_analytical_light_constants` `[read X:0x826de1d0,
  M:0x14087DB80]`: PS c12–c13 / VS c244–c245 = direction (or position) and
  intensity; PS bool 1 = directional; PS c69–c71 = gel projection. A light
  whose index is 0 writes intensity (0,0,0,9876).
- Sun shadowing on structure:
  - baked: `vmf[0].a` (per pixel: direction-bitmap alpha; per vertex: 2-bit
    mask) `[hlsl]`;
  - cloud gel: the sky reference's `cloud texture` projected along the sun
    onto the ground, `u,v = (x − z·Lx/Lz, y − z·Ly/Lz)/max(1, cloud scale)`
    plus a scroll of `cloud speed·time` in `cloud direction` degrees `[read
    X:0x826de1d0]`; applied as `analytical_mask = vmf[0].a·(1 − vmf[2].a +
    cloud.rgb·vmf[2].a)` `[hlsl templated/analytical_mask]`;
  - dynamic: the screen-space shadow mask from stage 7,
    `vmf[0].w *= mask.a; vmf[1].rgb *= mask.r` `[hlsl shadows/shadow_mask]`.
- Final term: `diffuse += analytical_mask · saturate(N·L) · intensity/pi ·
  vmf[0].w` `[hlsl entry_points]`.
- There is **no sun shadow cascade for the level**. Checked by reading every
  stage of `c_player_view::render` in both builds: the only shadow-map
  producers are `c_lightmap_shadows_view` (object shadows along the analytical
  light) and dynamic lights.
- Bounce light: `set_lightmap_bounce_light_constants` (PS c58, c59) is cleared
  to zero for passes 2 and 6 `[read X:0x826dd450]`.

### 3.7 A part with no lightmap

`c_lighting_interface::setup_structure_lighting_for_pass(pass, default sky |
0xFFBEEF00, true)` `[read X:0x826dd4b8, M:0x14087ECB0]`: the four lighting
constants come from the sky render_model's `default dual vmf` and the
analytical light from its `sun`, using scenario `structure bsps[bsp]/default
sky`. Entry point from §2.4 (normally `static_sh`). With no skies at all a
built-in default probe is used.

### 3.8 Loose kit tags against a cache

| Data | In loose tags? | Evidence |
| --- | --- | --- |
| Per-pixel bitmaps | yes, inline pixel data, `xbox360 byte order` flag set; `extract-bitmap` decodes both (direction → RGBA; intensity → three stacked layers) | `[tag]` 10 of 11 Lbsp tags reference a pair; m10_000 has none by design |
| Lightmap UVs for clusters | yes, as `lightmap texcoord` in the Lbsp `imported geometry/per mesh temporary[]/raw vertices` | `[tag]` |
| Lightmap UVs for per-pixel instances | yes, `imported geometry/per_instance_lightmap_texcoords[instance]/texture coordinates[]` (1220 of 5552 in m10_040, 35 of 2217 in forge_halo) | `[tag]` |
| Per-vertex lighting | yes, unpacked: `bsp per-vertex data[]/converted lightprobe[]` + `vertex buffer hdr scale` | `[tag]` |
| Probes, airprobes, scenery/machine probes | yes | `[tag]` |
| Any vertex or index buffer | **no**: `api resource` null, buffer indices unset on every mesh | `[tag]` 11 of 11 Lbsp, both sbsps |
| `bsp per-vertex run-time data`, `per_instance_lightmap_texcoords_vertex_buffer` | **no**, empty in 11 of 11 | `[tag]` |

So the lighting data is all present and decodable; the previewer builds the
buffers tool builds (§11).

## 4. Sky

- Defined by scenario `skies[]` (48 bytes): `sky` (must be a `scenery`
  object), `cloud scale`, `cloud speed`, `cloud direction`, `cloud texture`,
  `name`, `active on bsps` `[tag]`; `c_scenerio_sky_objects_helper::
  create_sky_object` rejects non-scenery `[read X:0x8320cab8]`.
- m10: one sky `sky_morning_overcast.scenery`; forge_halo: `sky_halo.scenery`
  with cloud 800 / 4 / 110 `[tag]`.
- There is no sky render method or entry point. The sky model uses ordinary
  `shader` / `shader_custom` (and a few terrain, halogram, water, glass)
  materials; its render_model has flag `this is supposed to be a sky` `[tag]`.
- Draw: the sky object is expanded into the visible-object list and drawn by
  the object renderer in the four modes of §1.2
  (`c_visibility_collection::expand_sky_object_into_real_object`
  `[read X:0x83036a18]`).
- Camera-relative transform: `c_object_renderer::adjust_sky_object_position`
  `[read X:0x82741570; M:0x140881570 located, not re-read]` moves every node
  by `(camera − root) · (1 − k)`, k = a byte/255 from the object's visibility
  record. k = 0 centres the sky on the camera; the source of k was not traced
  (open question 2). No separate scale or depth trick was seen: the sky is a
  normal depth-tested object.
- Per-cluster selection `[read X:0x82f3a488, 0x82f3a5e8, 0x8320cd00,
  0x826df198]`: scenario `zone sets[z]/pvs index` → `zone set pvs[p]/structure
  bsp pvs[b]`:
  - `attached sky indices[cluster]`: the sky object counts as living in those
    clusters; it is visible when one of them is.
  - `visible sky indices[cluster]`: which sky lights a point in that cluster
    (`sky_index_at_point`); NONE falls back to `structure bsps[b]/default sky`.
  - Both blocks are filled in loose scenarios `[tag]`: forge_halo attached =
    NONE on all 11 clusters of BSP 0 and 0 on the shared BSP's cluster;
    visible = 0 everywhere. m10 PVS 3 has visible = NONE on all clusters.
  - Tool-side source: sbsp `clusters[].scenario sky index` (invalid → BSP
    `default sky`) `[read X:0x8320cea8]`; set on 2 clusters of m10_000 and the
    one cluster of forge_halo_shared `[tag]`.
- Sun: render_model `sun` and `sky lights` (§3.6). The visible sun disc/flare
  is a `lens_flare` attachment on the sky object at marker `sun_flare`
  `[tag]`; lens flares draw in stage 16.
- Clouds: geometry of the sky model, plus the cloud-shadow gel of §3.6.

## 5. Atmosphere and fog

### 5.1 Tags and selection

- Scenario `atmosphere[]` (24 bytes: name, index, `atmosphere` → an
  `atmosphere_fog` (`fogg`) tag) `[tag]`; m10 has 4, forge_halo 1. Scenario
  `atmosphere globals` (`atgf`) holds patchy-fog texture settings and
  underwater settings. `sky_atm_parameters` is marked "NO LONGER USED" in its
  definition `[tag]`.
- `c_atmosphere_fog_interface::sample_atmosphere(cluster, camera)` `[read
  X:0x82723240, M:0x140803F60]`, once per view for the camera's cluster. It
  runs only if the game-state fog flag is on
  (`rasterizer_game_state_set_atmosphere_fog_enable`), the scenario has an
  `atmosphere globals` reference and at least one palette entry:
  1. One palette entry: weight 1 on entry 0.
  2. Otherwise each `atmosphere dumplings[]` volume containing the camera adds
     its `atmosphere` index with the volume's weight.
  3. If total weight < 1: the camera cluster's `atmosphere index` gets the
     rest.
  4. If still < 1: entry 0 gets the rest. (A cluster index ≤ 0 is treated as
     entry 0, so -1 also lands here.)
- So fog is one blended setting per view, not per drawn cluster.
- Blend `[read X:0x82775ff8, 0x82776280, 0x8279f558]`: each fog block is
  weighted by `blend × its own strength` (sky/ground: `fog thickness`; fog
  light: 1 if its intensity > 0), so colours average by strength; thickness
  itself averages by blend weight.

### 5.2 Tag postprocess (in place, at load)

`s_atmosphere_definition::postprocess` `[read X:0x8279ffc0, 0x8279f248,
0x8279f2e8]`:

- A cleared `Flags` bit zeroes that block's strength: Sky Fog → sky thickness,
  Ground Fog → ground thickness, Fog Light 1 → tint intensity, Patchy Fog →
  sheet density.
- Sky/ground: `fog color *= fog color intensity`.
- Fog light: with pitch p, yaw y and `r = saturate(angular radius/180)`:
  `direction = (1 − 0.9·cos(π·r)) · (cos p·cos y, cos p·sin y, sin p)`;
  `tint *= intensity`.
- Sky fog on but ground fog off: the two blocks are swapped and the flags
  changed to ground only.
- Unless `Dont Auto Calc Threshold`: `min fog threshold =
  clamp(0.0125 · clamp(B, 1e-4, 100)^−0.45, 0.008, 0.038)`, B = the brightest
  of sky colour, ground colour, fog-light tint.

### 5.3 Constants

`s_atmosphere_parameters::precalculate_runtime_constants` `[read X:0x82776408]`
builds seven vectors; `actual thickness = 0.01·t` (below 2e-4, `t = max(0,
2(t − 1e-4))`) `[read X:0x8279f1a0]`.

| Vector | Contents |
| --- | --- |
| 0 | sky colour, sky actual thickness |
| 1 | sky `fog height`, sky `base height`, sky `max fog distance`, `distance bias` |
| 2 | ground colour, ground actual thickness |
| 3 | ground `fog height`, ground `base height`, ground `max fog distance`, `saturate(1 − min fog threshold)` |
| 4 | fog-light direction (normalised), `radius_scale = 1/(1.001 − c)`, c = `(|direction| − 1)/−0.9` |
| 5 | fog-light colour, `radius_offset = −c · radius_scale` |
| 6 | `angular falloff steepness`, `distance falloff steepness`, `nearby cutoff percentage`, 0 |

Fog type = 0 none, 1 fog, 2 fog with fog light.

LUT constants — `calculate_screen_fog_LUT_constants(params, camera)` `[read
X:0x827767e8; M:0x14089BC90 located by its assert, not re-read]`:

```
K = log2(1000)
ground_top = ground.height + ground.base ; sky_top = sky.height + sky.base
ground_range = thickness_g > 1e-6 ? K/thickness_g : 100     (sky_range likewise)
if !ground_active: ground_top = sky_top − 1,  ground_range = sky_range
if !sky_active:    sky_top = ground_top + 1,  sky_range = ground_range
sky_top  = max(sky_top, ground_top + 30)
FLOOR    = min(ground_top, cam.z) − ground_range
CEILING  = min(sky_top, cam.z + sky_range)
MIDDLE   = min(both active ? ground_top : (CEILING+FLOOR)/2, (CEILING+FLOOR)/2)
N = log2(CEILING − FLOOR) ; M = log2(MIDDLE − FLOOR)
a = 2^(−N/(M − N)) ; b = N − M
LUT[0] = (10000, 0.0001, FLOOR, CEILING)
LUT[1] = (a, b, clamp(cam.z, FLOOR, CEILING), MIDDLE)
LUT[2] = (1/b, log2 a, log2 a, 0)
LUT[3] = (1/(CEILING−MIDDLE), −MIDDLE/(CEILING−MIDDLE), 1/(MIDDLE−FLOOR), −FLOOR/(MIDDLE−FLOOR))
```

Submission — `c_atmosphere_fog_interface::set_constants_internal(params,
type)` `[read X:0x82723648, M:0x1408049B0]`:

| Type | Used for | 360 registers | MCC |
| --- | --- | --- | --- |
| 0 | mesh vertex shaders (transparents) | VS c232–235 = LUT, c236–238 = fog light; fog table as vertex texture | cbuffer 0x6E registers 0–3, 4–6; vertex texture slot 5 |
| 2 | screen pass PS | PS c200–206 = the seven vectors; PS c232–235 = LUT if fog active | cbuffer 0x80 registers 0–6, 7–10 |
| 3 | screen pass VS | VS c232–238 = the seven vectors | cbuffer 0x6E registers 0–6 |

`enable_atmosphere(0, on)` sets VS bool 7 = on && fog active `[read
X:0x827225d8]`.

### 5.4 Where fog is applied

- **Opaque scene: a screen pass.** Opaque shaders compute no fog
  (`FOG_ENABLED` only `#ifndef BLEND_MODE_OFF`) `[hlsl shared/atmosphere,
  entry_points]`. `render_screen_atm_fog(type)` `[read X:0x82722c30,
  M:0x140803BA0]`, explicit shader 128 `screen_atm_fog`:
  1. Draw the LUT into the 256² fog table with entry `albedo`
     (`atmosphere_fog_table_ps`): `scene_z = pow(a·(1−v), b) + FLOOR`,
     `view_distance = u²·10000`, output `(sqrt(inscatter), extinction)`
     `[hlsl explicit/screen_atm_fog]`.
  2. Bind depth and the table; target accum_LDR, RGB writes only; blend mode
     15 (0 when the fog-only debug flag is set).
  3. Draw a 64-primitive grid with entry `default` (type 1:
     `…strip_ps`, no fog light) or `static_sh` (type 2: with fog light).
     Output rgb = `inscatter·g_exposure.r`, a = extinction, so the blend is
     `dst·extinction + inscatter` `[hlsl]`, `[inferred for blend mode 15]`.
  - Lookup `[hlsl shared/atmosphere_core: get_atmosphere_fog_optimized_LUT]`:
    `x = sqrt(dist/10000 · (|clamp(z,FLOOR,CEILING) − LUT[1].z| + 1e-4) /
    (|z − cam.z| + 1e-4))`, `y = exp2(log2(max(z − FLOOR, 1e-4))·LUT[2].x −
    LUT[2].y)`, `rgb *= rgb`.
  - Fog light `[hlsl]`: `rgb += pow(max(s, 1e-7), distance_falloff) · colour ·
    pow(saturate(dot(view, dir)·radius_scale + radius_offset),
    angular_falloff)`, `s = saturate(((1 − extinction) − nearby_cutoff) /
    (1 − nearby_cutoff))`.
- **Transparents: per vertex** in their own entry points, carried as
  `float4 inscatter_extinction : COLOR0`, from the same LUT sampled in the
  vertex shader; `out = lit·extinction + inscatter` `[hlsl entry_points]`.
- **Scattering model** `[hlsl shared/atmosphere_core: compute_scattering_core]`:
  two height-fog layers (sky, ground). Per layer `thickness_at_h =
  thickness·saturate((height − h)/height)²`, `extinction =
  saturate(exp(−thickness·d))`, `d = min(max(view_distance·ratio_in_fog +
  bias, 0), max_distance)`.
- **Patchy fog**: part of `atmosphere_fog` (sheet density, tints, heights,
  wind) plus `atmosphere_globals` (`Fog Bitmap`, sheet spacing). Queued as one
  transparent element when the patchy game-state flag is on and the
  performance throttle allows; drawn by `c_patchy_fog::render_patchy_fog`
  `[read X:0x8272f098, 0x8277bfd8 name]` with explicit shader 56
  `patchy_fog` `[hlsl explicit/patchy_fog]`.
- **Planar fog exists**: `structure_design` `planar fog set/planar fogs[]`
  (`appearance settings` → `planar_fog_parameters`, vertices, triangles)
  `[tag m10_030_planarfog: 3 fogs]`; zone sets carry `planar fog
  visibility`. Drawn by `c_planar_fog_render::build_visible_fog_list` /
  `render` `[read X:0x82789d80, 0x82789f50 names; call site read]` with
  explicit shader 142 `planar_fog`; meshes also read VS c250/c251
  `k_vs_planar_fog_constant_0/1` `[hlsl]`.

## 6. Level inputs the rest of the frame reads (list)

- Lightmap probes: Lbsp `probes`, `airprobes`, `scenery probes`, `device
  machine probes`; scenario `airprobes`; sky render_model `default dual vmf`.
- Analytical light per object: `analytical light index` + `stli` lights; sky
  `sun`.
- Cubemaps: scenario `cubemaps`, `structure bsps[]/cubemap bitmap group
  reference`, sbsp `cluster cubemaps`, instance `cubemap sample 0`.
- Shadow mask, albedo, normal, depth, `scene_ldr_texture` (refraction).
- Atmosphere constants and fog table (transparents, particles, decorators).
- Exposure: `g_exposure`, `g_alt_exposure` (self-illum scale).
- Wetness: `scenario_wetness_bsp_data`, per-vertex wetness bitmap.
- Wind: `structure bsps[]/wind`.
- Weather palette and `rain_definition`; rain occlusion map.
- Performance throttles; scenario `global ssao`; `camera effects`.
- Decorator sets, decal palette and placements, cheap-light marker refs,
  `stli` light instances.
- Structure seams, zone-set PVS, cluster PVS.

## 7. Camera effects

`c_player_view::setup_camera_fx_parameters` `[read X:0x8272ae78,
M:0x140838800]` → `c_camera_fx_values::update` `[read X:0x82733898]`.

- Sources, in fall-through order per parameter (`choose_valid_parameter`
  `[read X:0x827336c8]`; a parameter with flag bit 0 `use default` defers to
  the next): scripted settings of the window → the rain camera-fx tag while
  raining → active vision mode → the camera cluster's palette entry tag
  (scenario `camera fx palette[clusters[].camera fx index]/cluster camera_fx
  tag`) → scenario `camera effects` → game globals default.
- Palette entry overrides (`flags`) `[read X:0x82733898]`, `[tag]`: `force
  exposure` (fixed, value = `forced exposure`), `force auto-exposure`
  (auto, brightness target read from the same float as `forced exposure` in
  the 360 code), `override exposure bounds` (`exposure min/max`), `override
  inherent bloom` (the code applies both `inherent bloom` and `bloom
  intensity` under this one bit).
- Exposure (`s_real_exposure_parameter::calculate_new_value` `[read
  X:0x82732f20]`), in stops:
  - `auto-adjust target` flag set: `target = last exposure + auto-exposure
    screen brightness − measured`, where measured is the 1×1 exposure surface
    read back as a half float.
  - flag clear: `target = exposure`.
  - `target = clamp(target, minimum, maximum)`; current moves toward it by
    `k = min(blend speed, 0.05·|current − target|)` per update, with a
    historic min/max hold.
- Render exposure `[read X:0x8272b0f8]`: `g_exposure.r = 2^(stops +
  g_exposure_stops + screen-effect bias) · scale`; 0.67 when postprocess
  settings are absent. Self-illum (`g_alt_exposure`) `= 2^(s' − stops)`,
  `s' = (stops − self_illum_preferred)·self_illum_scale + self_illum_preferred`
  `[read X:0x8272b198, 0x82733898]`.
- Bloom `[read X:0x82696c48, M:0x1408428C0]`, `[hlsl postprocess/*]`:
  half-res copy of the scene → `downsample_2x2_block_bloom` with
  `bloom = colour·(scale.x·I + scale.y)` (the two scales are the values
  updated from the parameters at offsets 40 and 56 of the tag,
  `bloom_highlight` and `bloom_inherent` by field order `[inferred]`) → blur chain
  (`postprocess_bloom_buffer`) tinted by `bloom_large/medium/small_color` →
  final composite.
- Final composite `[hlsl postprocess/final_composite_base]` (explicit 18; 33
  with depth of field; 74 with HUD turbulence):

```
combined = sample(scene) * float4(g_exposure.ggg, 32)
blend    = combined + sample(bloom).rgb * 8
blend    = pow(blend, gamma.z) ; blend = saturate(mul(float4(blend,1), color_matrix))
```

  - **No tone curve**: `apply_tone_curve` is defined and commented out in all
    four entries `[hlsl]`.
  - No colour-grading LUT: 0 of 462 shader files match
    `color_grad|lut_3d|colorgrade`. Grading is `gamma` plus the 4×3
    `color_matrix`, which comes from screen-effect hue/saturation/filter
    settings (`c_hue_saturation_control::
    set_hue_saturaton_and_color_filters`) `[read X:0x82696c48]`.
  - MCC writes luma to alpha for FXAA (explicit 166) `[hlsl]`.
- SSAO: scenario `global ssao` → `ssao_definition` (type off / hdao large 32 /
  large 64 predicated / small 24 / screenshot / debug mask, weights, ranges)
  `[tag]`; drawn in stage 7 `[read X:0x8272dbe0]`; only `hdao` (explicit 154)
  and `ssao_downsample_depth` (98) have compiled shaders `[tag]`. A
  performance-throttle flag disables it.
- With no scenario settings the chain ends at the game-globals default
  `camera_fx_settings`. `camera_fx_settings` has no tone, grading or SSAO
  fields `[tag]`.

## 8. Water

- Storage `[tag]`: a part with flag `is water surface` (always on a `world`
  mesh; 8 in m10_040, 6 in forge_halo) whose material is a `shader_water`;
  mesh `water indices start`; raw data in `per mesh temporary[]/raw water
  data[]` (`raw water indices`, `raw water vertices` with a `base texcoord`).
  Water volumes for physics and underwater fog are in `structure_design`.
- Water parts are excluded from every pass of §2.2 (assert in
  `render_mesh_part` and `render_cluster_mesh_part`).
- Passes `[read X:0x82780670]`: in stage 11, after dynamic lights —
  1. resolve scene colour to `accum_resolve_camo`, bind as the refraction
     texture with its size in PS c14;
  2. `render_underwater_fog` when the camera is under water;
  3. `render_tessellation` then `render_shading` (entry points `water
     tessellation`, `water shading`; pass numbers 9 and 10);
  4. resolve depth again.
  Occlusion-query boxes for water are submitted in stage 5.
- Shader `[hlsl water/water, water_shading]`: the rmdf's entries are renamed
  (static_per_pixel = dense tessellated; single_pass_per_pixel / per_vertex =
  flat). With `pc` defined the vertex input is one record per triangle (three
  vertices' position, uv, tangent, binormal, lightmap uv, plus barycentrics).
  Lighting is `vmf[1].rgb + vmf[0].a` from the lightmap sample when one
  exists, else 1. No fog call. Output `× g_exposure.r`.
- Faithful minimum for a static surface `[inferred from the shader]`: one flat
  entry, water colour × lightmap intensity, bump from the wave arrays,
  reflection as the material's option says, refraction from the resolved
  scene.

## 9. Structure-attached visuals

| Feature | Finding |
| --- | --- |
| Decals on structure | Decal system draws twice: `render_all(0)` into albedo/normal (stage 5), `render_all(1)` after static lighting (stage 9) `[read X]`. Placements: scenario `decals` (1176 in m10, 0 in forge_halo), `decal palette`; sbsp `runtime decals` empty in loose tags `[tag]`. Round 2 |
| Cubemaps | `render_method_submit_dynamic_cubemap(sampler 16, bitmap index, bsp)` `[read X:0x826d6210]`: image = `structure bsps[bsp]/cubemap bitmap group reference` bitmap[index] (must be a cube map); LOD bias `0.25·b − 6`, b = byte 7 of that bitmap image record (field not named here); blend weight fixed at 1. Cluster parts use `cluster cubemaps[0]/cubemap bitmap index` `[read X:0x827629d8]`; instances use `cubemap sample 0/bitmap index` `[read X:0x826f0b90]`. Structure uses map 0 only `[hlsl must_be_environment]`. Missing → rasterizer-globals default. Both index fields are empty in loose sbsps `[tag]`; scenario `cubemaps` (121 / 25 points) and the cubemap bitmaps exist |
| Structure seams | `structure_seams` tag (29 seams on m10); instance `seam bit vector`; no draw-path effect seen in the functions read |
| Wind | `structure bsps[]/wind`; consumer not read (decorators/foliage, round 2) |
| Weather / rain | scenario `weather palette` → `rain_definition`; rain occlusion map and splash ripples in stage 7, rain particles in stage 14, rain sheet queued in stage 12 on 360 only. `structure_design` `m10_rain_occluders` holds rain-blocker geometry `[tag]` |
| Light shafts / god rays | None in shader source: 0 of 462 files match `shaft|god_ray|godray|light_shaft|crepuscular` |
| Lights placed in the level | `stli` `generic light definitions` / `generic light instances` (e.g. 38 / 155 in m10_030); scenario `light volumes` = 0 in both levels `[tag]`. Round 2 |
| Wetness | `scenario_wetness_bsp_data` + per-vertex wetness bitmap; `setup_cluster_wetness_constants` / `setup_cluster_instance_wetness_constants` per part `[read X call sites]`; one bit per vertex in a texture `[hlsl templated/wetness]` |
| Breakable surfaces | Material `breakable surface index` ≠ 255 limits which subparts draw and adds crack rendering for transparent parts `[read X:0x826edd20]` |
| Performance throttles | `performance_throttles` tag (scenario ref, else `game performance throttles`): flags disable object PRT, patchy fog, cheap particles, ssao, chud turbulence, decorator instances, rain, fxaa, motion blur; plus LOD and fade scales `[tag]`. Read uses: bit 0 PRT, bit 3 patchy fog, bit 6 turbulence `[read X:0x82729770]`. `is_single_pass_rendering_only` is a forced flag or derives from three throttle values `[read X:0x826ff3f8]` |
| MCC "enhanced" switches | `high_quality_shadows`, `high_quality_shadow_filter` (§1.3). No other MCC-only switch was found in the functions read; the settings UI mapping was not traced |

## 10. Multiple BSPs

- Active BSPs come from the zone set: `zone sets[z]/bsp zone flags` `[tag]`,
  `[read X:0x82f3a488]`. m10 has 19 zone sets, e.g. `3kiva` = 000 + 040 + 050,
  `outpost_interior` = 070 + 080; forge_halo `mp` = both BSPs.
- The renderer loops active BSPs; per BSP it holds a lightmap type, Lbsp
  pointer and render geometry `[read X:0x826eba48]`. Lightmap textures and the
  cubemap bitmap group are rebound on each BSP change (§2.2, §9).
- A BSP without a valid lightmap draws from its sbsp geometry with default
  lighting while its neighbours draw lightmapped.
- Sky and "visible sky" are per zone-set PVS, per BSP, per cluster (§4).
- Scenario `structure bsps[]/lightmap setting/extra lighting bsp flags` is a
  bake-time input only (name; not read at run time in the functions covered).

## 11. What loose tags lack

| Built by tool / at load | Evidence | Previewer must |
| --- | --- | --- |
| All vertex and index buffers (sbsp, Lbsp, imposters) | `[faux geometry_definitions.cpp:1145-1348]`; `[tag]` null `api resource` | build from `per mesh temporary/raw vertices` (96-byte `s_raw_vertex`) and raw indices |
| Lightmap-UV stream for cluster meshes | `[faux :368-374]` | take `lightmap texcoord` from the **Lbsp** raw vertices |
| Per-instance lightmap-UV buffers | `[faux :1260-1291]` | take from `per_instance_lightmap_texcoords[]` |
| Per-vertex lightprobe buffers + run-time records | `[faux scenario_lightmap_definitions.cpp:81-138]` | pack or decode `converted lightprobe` directly (§3.4) |
| PRT ambient buffer | `[faux :427-483]` (mean of three channels, clamped) | derive from `per_mesh_prt_data` if PRT is wanted |
| Mesh `lighting policy` | `[faux :801-821]` | compute: vertex colour → 0, PRT ambient → 2, else 1 |
| Cluster `atmosphere` / `camera fx` / `weather` indices | `[read X:0x82fec0a8]` | copy from scenario `scenario cluster data` |
| Cluster cubemaps, instance cubemap sample | empty `[tag]`; builder not in faux source (grep of `source/` finds definitions only) | choose a cubemap per cluster/instance itself |
| Decorator sets/buffers, runtime decals | empty `[tag]` | round 2 |
| Atmosphere tag postprocess | `[read X:0x8279ffc0]` | apply §5.2 to the raw tag values |
| Water buffers and bounds | `[faux :1247-1257]` | build from `raw water data` |
| Instance imposter transition distance, group spheres | already filled `[tag]` | nothing |
| Zone-set PVS sky indices | already filled `[tag]` | nothing |
| Render-method postprocess (templates only in the kit) | known from the object work | as for objects |

## 12. Shader source map

Compiler-set defines (not in source): `entry_point=<name>`,
`vertex_type=s_<x>_vertex`, `deform=deform_<x>`, `VERTEX_SHADER` /
`PIXEL_SHADER`, `pc`, `DX_VERSION=11`, `_standard_vs`, and the per-category
function macros `[hlsl]`.

| Pass | rmdf / explicit shader | Source file | Functions |
| --- | --- | --- | --- |
| albedo | shader, custom, halogram, mux, foliage, terrain | `templated/shader` etc. → `templated/entry_points`; terrain → `templated/terrain_new` | `albedo_vs` / `albedo_ps` |
| static per pixel | same | same | `static_per_pixel_vs/ps` |
| static per vertex | same | same | `static_per_vertex_vs/ps` |
| static probe | same | same | `static_sh_vs/ps` |
| static PRT ambient | same | same | `static_prt_ambient_vs` / `static_prt_ps` |
| vertex colour lighting | shader, halogram | same | `static_per_vertex_color_vs/ps` |
| single-pass ×4 | shader, custom, foliage | same bodies, macro-renamed, `SINGLE_PASS_LIGHTING_ENTRY_POINT` | — |
| dynamic light ×4 | shader, custom, terrain, mux, halogram | `entry_points` | `default_dynamic_light_vs`, `dynamic_light_ps`, `…_cine_ps`, `…_hq_shadows_ps`, `…_cine_hq_shadows_ps` |
| shadow generate / z prepass | all opaque | `shadows/shadow_generate` | `shadow_generate_vs/ps` |
| lightmap decode | — | `templated/lightmap_sampling`, `shared/spherical_harmonics`, `templated/analytical_mask`, `shadows/shadow_mask` | §3 |
| water | water | `water/water`, `water_tessellation`, `water_shading` | §8 |
| instance imposter | explicit 117 | `explicit/render_instance_imposter` | default = polygon, albedo = card |
| screen fog | explicit 128 | `explicit/screen_atm_fog`, `shared/atmosphere_core`, `shared/atmosphere_lut` | §5.4 |
| planar / patchy fog | explicit 142 / 56 | `explicit/planar_fog`, `explicit/patchy_fog` | |
| shadow onto single pass | explicit 144 | `shadow_single_pass_apply` | |
| bloom, exposure | explicit 159, 5, 11/12, 35 | `postprocess/downsample_2x2_block_bloom`, `downsize_2x_to_bloom`, `blur_11_*`, `exposure_downsample` | |
| final composite | explicit 18 / 33 / 74 | `postprocess/final_composite_base` | §7 |
| AO | explicit 154, 98 | `postprocess/hdao`, `ssao_downsample_depth` | |
| decals | decal rmdf | `effects/decal` | `default` |

Scopes `[hlsl templated/templated_globals]`: lit + `BLEND_MODE_OFF` →
`SCOPE_LIGHTING_OPAQUE` (reads albedo/normal/shadow mask); lit + blended →
`SCOPE_TRANSPARENTS` + `SINGLE_PASS_LIGHTING` (reads scene colour and depth,
computes fog). The 360 register numbers used in this report are the
`DX_VERSION == 9` half of `hlsl_constant_global_list`; the DX11 half binds by
`k_…` name into cbuffers.

## 13. Open questions

1. **accum_LDR format in play.** The surface has RGBA16F and R11G11B10F
   specialisations; the selector (`c_surface::get_surface_accum_LDR` and the
   group's current specialisation) was not read in MCC. Auto exposure reads
   intensity from scene alpha `[hlsl exposure_downsample]`, which the
   R11G11B10F form lacks.
2. **Sky parallax factor k** (§4): the byte at +83 of the visible-object
   record; its writer was not traced. MCC `adjust_sky_object_position` was
   located but not re-read.
3. **Second vertex stream slot**: the code prefers `vertex buffer indices[2]`
   over `[1]`; which slot tool fills for the lightmap UV versus vertex colour
   was not confirmed in faux.
4. **Per-pixel clusters also carry a `full lightprobe data` per-vertex block**
   (all zero in the 5 blocks sampled `[tag]`). No reader was found in the
   draw path; purpose unknown.
5. **Cubemap assignment**: who fills `cluster cubemaps` and `cubemap sample 0`
   (not in faux `source/`; no run-time builder was looked for).
6. **`g_min_single_pass_rendering_distance`** and the per-instance single-pass
   distance table values were not read.
7. **z-buffer / blend / stencil mode numbers** (z modes 0/1/2, blend mode 15,
   stencil 9 and 26) were not decoded into states.
8. **MCC `sub_1408693A0(view, 1, 1)`** before lens flares is unidentified.
9. **Game-state flags** gating atmosphere, planar and patchy fog: the setters'
   callers (scenario type, scripts) were not traced.
10. **`force auto-exposure` reads the `forced exposure` float** in the 360
    decompile; not re-checked in MCC.
11. **Lightmap bitmap decode in Baboon**: the loose bitmaps carry `xbox360 byte
    order`; `extract-bitmap` output looks coherent (empty texels agree between
    the pair) but was not compared with a reference.
12. **`g_direction_lut` channel order** (`.wzyx` on a signed 16-bit texture)
    and the fact that the shader can index 0–127 into a 92-entry LUT.
13. **Structure functions read on 360 only**: the part iterators and
    handlers, the single-pass instance rule, the imposter renderer, the
    visibility fade, the stream-binding rule, cubemap submit, water, camera-fx
    update and the atmosphere accumulate/normalise/postprocess functions. The
    MCC callers and the functions around them agree, but these bodies were not
    re-read.
14. **Dumpling weights** (`scenario_dumpling_test_point`) were not read; m10
    has one atmosphere dumpling.

## Appendix A — MCC constant ids seen

`id = (cbuffer index << 16) | register` `[read M:0x14083C6F0]`.

| Id | 360 register | Constant |
| --- | --- | --- |
| 0x500000 (4) | VS c240–243 | lighting constants (vMF) |
| 0x520002 (2) | VS c244–245 | analytical light direction, intensity |
| 0x520005 | VS c247 | `per_vertex_lighting_offset` |
| 0x530000 | PS c16 | camera position |
| 0x550000 (4) | PS c1–4 | lighting constants (vMF) |
| 0x560000 (2) | PS c12–13 | analytical light direction, intensity |
| 0x56000C | PS c74 | `p_lightmap_compress_constant_0` |
| 0x56000D | PS bool 1 | analytical light is directional |
| 0x6E0000 (4 / 7), 0x6E0004 (3) | VS c232–238 | atmosphere LUT / seven vectors, fog light |
| 0x800000 (7), 0x800007 (4), 0x80000B (4) | PS c200–206, c232–235, c213–216 | screen fog: seven vectors, LUT, view inverse |
| 0x810000, …04, …08, …0C | VS c16, c20, c24, c28 | screen fog matrices |

## Appendix B — functions named in `reach_tag_test.exe.i64`

`c_player_view__render` 0x140834490, `…__render_albedo` 0x140835880,
`…__render_static_lighting` 0x140837360, `…__render_fullscreen_shadow_buffer`
0x1408365F0, `…__render_transparents` 0x1408376E0,
`…__setup_camera_fx_parameters` 0x140838800;
`c_structure_renderer__render_z_prepass` 0x14080CBA0, `…__render_albedo`
0x14080A6B0, `…__render_single_pass_lighting` 0x14080BD50,
`…__render_static_lighting` 0x14080BE40, `…__render_decorators` 0x140831790,
`…__render_cluster_mesh_part` 0x14080ABF0,
`…__render_transparent_instance_mesh_part` 0x14080C870,
`…__reset_bsp_cached_data` 0x14080CBF0; `select_mesh_entry_point_for_pass`
0x14084C910; `render_mesh_part` 0x14084B960;
`update_cluster_instance_stream_and_determine_lighting_attributes`
0x14080CF80; `render_method_submit_set_bsp` 0x140818970;
`scenario_structure_bsp_get_render_geometry` 0x14016D710,
`scenario_structure_bsp_get_lightmap_bsp_type` 0x14016D6E0,
`scenario_lightmap_find_bsp` 0x140155990; `c_lighting_interface__*`
0x14087CF40, 0x14087D370, 0x14087DB80, 0x14087E6C0, 0x14087ECB0;
`c_atmosphere_fog_interface__*` 0x140803BA0, 0x140803F60, 0x1408049B0;
`calculate_screen_fog_LUT_constants` 0x14089BC90;
`c_object_renderer__submit_and_render_sky` 0x1408856C0,
`…__adjust_sky_object_position` 0x140881570; `c_imposter_renderer__render`
0x1408137D0; `c_lights_view__render` 0x14082CBF0;
`c_water_renderer__render_water` 0x140810560;
`c_screen_postprocess__postprocess_player_view` 0x1408428C0;
`c_render_surfaces_interface__initialize_surfaces` 0x14084A150;
`c_surface_group__create` 0x140849480;
`c_rasterizer_states__setup_states_for_pass` 0x1407CAD20;
`c_rasterizer_constant_buffers__set_constant_bytes` 0x14083C6F0.
