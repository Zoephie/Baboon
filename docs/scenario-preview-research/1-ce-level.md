# Halo CE (MCC build): how a level's world is drawn

Round 1 research for the scenario previewer. Scope: everything in a world view that is not a placed object.
Placed objects, dynamic lights and effects are listed where they sit in the frame and left for round 2.

## 0. Method, sources, conventions

| Tag | Meaning |
|---|---|
| `[read]` | Decompiled this round. Function name and address follow. `MCC` = `haloce_mcc_tag_test.exe` (the target), `HCEX` = `HCEX_Release.xex` (Xbox 360 Anniversary, Bungie names and types). |
| `[tag]` | Seen in a kit tag under `~/Halo/haloce_mcc/tags`; tag and field named. |
| `[src]` | Read in the kit shader source under `~/Halo/haloce_mcc/shaders`. |
| `[inferred]` | Not read directly; reasoning given. |

- MCC names used below are HCEX's names for the function that matches by structure, call order and constants. MCC functions were renamed in the database to match (169 names, saved).
- Where the two builds differ, MCC is stated and the difference flagged. Sapien was not opened.
- Tag offsets are decimal byte offsets into the tag struct, from `definitions/haloce_mcc/<group>.json`; they match the offsets the MCC code uses.
- Render-state numbers are D3D9 `D3DRS_*`/`D3DSAMP_*` ids. The MCC build keeps the D3D9 state interface over D3D11 `[read]` (`rasterizer_dx9_set_render_state` MCC 0x717DC0 asserts `state<D3DRS_MAX`). The id-to-name mapping (7 ZENABLE, 14 ZWRITEENABLE, 15 ALPHATESTENABLE, 19 SRCBLEND, 20 DESTBLEND, 22 CULLMODE, 23 ZFUNC, 24 ALPHAREF, 27 ALPHABLENDENABLE, 168 COLORWRITEENABLE, 171 BLENDOP; blend 1 ZERO, 2 ONE, 6 INVSRCALPHA, 7 DESTALPHA, 9 DESTCOLOR; cmp 3 EQUAL, 7 GREATEREQUAL; sampler 1/2/3 ADDRESSU/V/W, 5/6/7 MAG/MIN/MIP, address 1 WRAP 3 CLAMP, filter 1 POINT 2 LINEAR 3 ANISOTROPIC) is the standard D3D9 numbering `[inferred]`.
- Kit surveys cover every tag of the group under the kit `tags` folder, parsed with a throwaway classic-tag reader (`/private/tmp/claude-501/s/040677744439/scratchpad/r1-ce/ctag.py`, scripts and JSON results beside it): 96 `scenario_structure_bsp`, 59 `scenario`, 37 `sky`, 18 `fog`, 315 distinct `shader_environment` referenced by structure. Every sbsp parsed to its exact file length.

## 1. Frame order for a world view

### 1.1 Top level

| Step | Function | What |
|---|---|---|
| Frame | `render_frame` `[read]` MCC 0x8267B0, HCEX 0x83707A40 | `rasterizer_frame_begin` (game time = ticks/30 + dt), `rasterizer_windows_begin`, then per window: `render_player_frame`. After all windows: `rasterizer_windows_end`, `rasterizer_frame_end`. |
| Per player window | `render_player_frame` `[read]` MCC 0x826C30, HCEX 0x83707728 | Finds the camera's leaf/cluster/sky (4.2), computes fog (5), clamps `z_far` to fog (5.3), builds frusta, optionally renders the mirror view first (9.2), then `render_window`. |
| Scene | `render_window` `[read]` MCC 0x827110, HCEX 0x83707268 | The ordered passes below. Identical call order in both builds. |
| End of windows | `_rasterizer_windows_end` `[read]` MCC 0x83F9B0 | MCC only: full-screen blit of the scene target to the back buffer through `psh/color_correction.psh` (7). |

Targets `[read]` MCC `_rasterizer_window_begin` 0x83F2A0, `rasterizer_set_target` 0x8565D0:
- The scene draws to rasterizer target 1 ("render primary"); target 2 is the mirror view; target 8 is the water bump target (4 mip levels); target 0 is the back buffer.
- Clear colour = `fog.atmospheric_color` (black when the debug drawing mode is 1). HCEX `_rasterizer_window_begin` 0x8369D8E8 does the same.
- **MCC depth is reversed**: depth is cleared to 0.0 (`ClearDepthStencilView(dsv, 3, 0.0, 0)`) and opaque passes test `ZFUNC = 7` (GREATEREQUAL). `[read]` MCC 0x8565D0, 0x84C0D0. The Xbox/PC convention (clear 1, LESSEQUAL) is the mirror image; a GL previewer can use either as long as it is consistent `[inferred]`.

### 1.2 Passes inside `render_window`

MCC wraps most passes in a debug marker; the marker string is given because it names the pass. `(R2)` = round 2.

| # | MCC marker | Call (MCC address) | Draws | State that matters |
|---|---|---|---|---|
| 0 | | `structure_visibility_compute` 0x895BA0, `rasterizer_window_begin` | Visible clusters/surfaces; set target, clear, fog constants | Clear to atmospheric fog colour |
| 1 | | `render_sky` 0x831FC0 | Sky model, queues sky lens flares (4) | Depth test off, drawn immediately in model order |
| 2 | | `first_person_weapon_render_update`, `lights_preprocess_scene` 0x7FB590 | (R2); also submits structure lens flares per visible cluster (9.1) | |
| 3 | | `render_objects` 0x830B60 | Opaque object geometry (R2); transparent parts queue | Depth write |
| 4 | | `structure_render_preprocess` 0x8940F0 | Builds this frame's triangle list from visible surfaces | |
| 5 | `lightmaps` | `structure_render_lightmaps` 0x893DF0 | Structure lightmap pass (2.5, 3) | Depth test GE + **depth write**, no blend, alpha test |
| 6 | `occlusion` | `rasterizer_lens_flares_submit_occlusion_tests` 0x83A9A0 | Lens flare occlusion queries | |
| 7 | `shadows` | `render_object_shadows` 0x830AD0 | Object shadows onto structure (R2; `env_shadow`) | |
| 8 | `diffuse` | `lights_render_diffuse` 0x7FC690 | Dynamic lights on structure (R2; `env_diffuse_lights`) | Additive into the lighting buffer `[inferred]` |
| 9 | `decals layer 2`, `3` | `rasterizer_decals_begin/draw/end` 0x834060.. per visible cluster | Decal layers "light" (2) and "alpha-tested" (3). Layers 0, 1 and 2 are skipped when the environment-decals debug toggle is off or the debug drawing mode is set; 3 and 4 always run | Before the diffuse multiply |
| 10 | `diffuse texture` | `structure_render_diffuse_texture` 0x893C30 | Structure base/detail textures | Blend DESTCOLOR,ZERO (multiply), depth EQUAL, no depth write |
| 11 | `decals layer 0`, `1` | same | Decal layers "primary" (0), "secondary" (1) | |
| 12 | `specular` | `lights_render_specular` 0x7FC880, `structure_render_specular_lightmaps` 0x8945B0 | Dynamic specular (R2); lightmap specular | Blend DESTALPHA,ONE; depth EQUAL |
| 13 | `reflection` | `structure_render_reflection_lightmap_masks` 0x894210, `..._mirrors` 0x894250, `structure_render_reflections` 0x894290 | Reflection mask into dest alpha; mirror reflection; cube-map reflection | See 2.7 |
| 14 | `transparent structure` | `structure_render_transparent_geometry` 0x894620 | **Queues** transparent structure materials (8). "Draw before fog" water draws here | |
| 15 | `fog` | `structure_render_fog` 0x893CB0 | Atmospheric + planar fog over opaque structure (5.4) | Blend ONE,INVSRCALPHA; depth EQUAL |
| 16 | | `game_engine_post_rasterize_objects` | (R2) | |
| 17 | `particles` | `weather_particle_systems_render` 0x531430, `render_particles`, `particle_systems_render`, `render_contrails_normal` | Weather (9.4), effects (R2) | |
| 18 | `transparent water` | `rasterizer_transparent_geometry_draw(1)` 0x83D980 | Sorts all queued groups; draws "draw before water" decal shaders and water | |
| 19 | `decals layer 4` | | Decal layer "water" | |
| 20 | `detail` | `structure_render_detail_objects` 0x891C10 | Detail objects (9.3) | |
| 21 | `transparent non-water` | `rasterizer_transparent_geometry_draw(0)`, `rasterizer_transparent_geometry_stop` | Every other queued transparent group, back to front | Depth test GE, no depth write |
| 22 | `fog` | `structure_render_fog_screen` 0x893D30 | Fog screen, two sub-passes (5.6) | |
| 23 | `lens flares` | `rasterizer_lens_flares_draw` 0x839E40 | All queued lens flares | |
| 24 | | `interface_draw_screen` | HUD | |
| 25 | `screen flash` | `rasterizer_screen_flash` 0x834A50 | Player screen flash | |
| 26 | | UI widgets, `bink`, `debug draw`, `rasterizer_window_end` | | |

Decal layer numbers `[tag]` `decal.layer` enum {primary, secondary, light, alpha-tested, water}. The decal draw code itself was not read.

HCEX `render_window` 0x83707268 has the same order without the markers; in HCEX the three `rasterizer_environment_fog_screen_*` are empty stubs (0x8378FFA0..), so fog screen is MCC-only among the two databases `[read]`.

## 2. Structure BSP geometry

### 2.1 What is in the tag

`scenario_structure_bsp` (648 bytes) `[tag]`:

| Offset | Field | Use |
|---|---|---|
| 0 | `lightmap bitmaps` (tag ref, index at +12) | Lightmap bitmap group; index −1 switches the whole BSP to "no lightmaps" |
| 44..148 | `default ambient color`, `default distant light 0/1`, `default reflection tint`, `default shadow vector/color` | Zero in a30_a `[tag]`; consumer not traced (object lighting, R2) |
| 176 | `collision bsp` | Camera leaf lookup |
| 224 | `leaves` (16 bytes; cluster at +8) | Leaf → cluster |
| 248 | `surfaces` (6 bytes: 3 × uint16) | Triangles, indices relative to the owning material's vertex buffer |
| 260 | `lightmaps` (32 bytes) | `bitmap` (short, +0), `materials` block (+20) |
| 284, 296 | `lens flares`, `lens flare markers` | 9.1 |
| 308 | `clusters` (104 bytes) | 4.2, 5, 9 |
| 364 | `breakable surfaces` | 2.9 |
| 376, 388, 400 | `fog planes`, `fog regions`, `fog palette` | 5 |
| 436, 448 | `weather palette`, `weather polyhedra` | 9.4 |
| 576 | `markers` | Not read by any render function seen this round |
| 588 | `detail objects` | 9.3 |
| 600 | `runtime decals` | 9.5 |

Material (256 bytes) `[tag]`:

| Offset | Field | Use |
|---|---|---|
| 0 | `shader` (ref; tag index at +12) | Chooses the pass set by shader type |
| 16 | `shader permutation` (short) | Bitmap index = permutation mod bitmap count, for every texture of the shader |
| 18 | `flags`: bit 0 `coplanar`, bit 1 `fog plane` | Transparent submit only (8.1) |
| 20, 24 | `surfaces` (first), `surface count` | Range in `sbsp.surfaces` |
| 28 | `centroid` | Transparent sort key |
| 40..155 | `ambient color`, `distant light count`, two distant lights, `reflection tint`, `shadow vector`, `shadow color` | 116-byte `render_lighting` copied for transparent surfaces |
| 156 | `plane` | Passed to transparent draw when `coplanar` |
| 172 | `breakable surface` (short) | 2.9 |
| 176 | `vertex buffers[2]` (20 bytes each: type word, pad, count +4, offset +8, two runtime pointers) | [0] rendered vertices, [1] lightmap vertices |
| 216 | `uncompressed vertices` (data) | **What MCC draws** |
| 236 | `compressed vertices` (data) | Not read by the MCC tag build |

Kit facts `[tag]` (96 sbsp):
- Materials partition `sbsp.surfaces` contiguously in tag order (lightmap order, then material order); no triangle index exceeds its material's vertex count (checked a30_a, bloodgulch).
- Every sbsp has a `lightmaps[]` element with `bitmap = −1` that holds the materials with no lightmap: one such element in 89 sbsps, two in the 7 that have no lightmap bitmap group at all (b40_b1, b40_b2, b40_c2, c40_a1, c40_a2, and the material-less d40_space and ui).
- Material flags over all 16406 materials: 0 on 12737, `coplanar` on 3662, `coplanar` + `fog plane` on 7 (all water).
- All 96 carry both vertex blobs (none empty).
- The vertex-buffer type words in the tag are stale: `(0,0,0,0)` or `(0,0,0x0200,0)`; the game overwrites them at load.

### 2.2 Vertex formats

`[read]` MCC `structure_bsp_material_postprocess_vertex_buffers` 0x8905B0, vertex size table 0xB30830 (`rasterizer_vertex_type_get_size` 0x838B60), declarations `rasterizer_dx9_shaders_vdecl9_initialize` 0x85C0D0 (element tables 0xB38310, 0xB38248).

`uncompressed vertices` = `count0 × 56` bytes of rendered vertices followed by `count1 × 20` bytes of lightmap vertices. The game accepts exactly `count0×56 + count0×20` (with `count0 == count1`) or `count0×56` (no lightmap vertices); anything else is the error "postprocess: structure vertices are %ld bytes but should be %ld or %ld bytes".

| Vertex type | Size | Layout | Stream |
|---|---|---|---|
| 0 environment uncompressed | 56 | position float3 @0, normal float3 @12, binormal float3 @24, tangent float3 @36, texcoord float2 @48 | 0 |
| 2 environment lightmap uncompressed | 20 | incident radiosity float3 @0 (`NORMAL1`), lightmap texcoord float2 @12 (`TEXCOORD1`) | 1 |
| 1 environment compressed | 32 | position float3, normal/binormal/tangent packed 11:11:10 in 3 × uint32, texcoord float2 | not used by MCC |
| 3 environment lightmap compressed | 8 | packed normal uint32, texcoord 2 × int16 (÷32767) | not used by MCC |

- **The vertex blobs are little-endian inside the otherwise big-endian tag** `[tag]`: a30_a `lightmaps[0]/materials[0]` first vertex decodes LE to position (86.204, 22.397, 116.698), normal (−0.9994, 0.0341, 0), binormal (0, 0, −1), tangent (0.0341, 0.9994, 0), uv (0.7819, 0.0007); BE gives garbage. Lightmap vertex 0: radiosity (−0.455, −0.345, 0.536), uv (0.811, 0.397); the compressed copy holds the same uv as (26571, 13000)/32767.
- The incident radiosity vector is **not unit length** (length 0.78 in that sample); its squared length is the "radiosity accuracy" (3.3).
- Materials in the `bitmap = −1` lightmap have `vertex buffers[1].count = 0` `[tag]`.
- Compressed layouts are `[inferred]` from sizes and the decoded sample; MCC never touches them.
- HCEX (cache build) also draws types 0 and 2, read from the cache file `[read]` HCEX `structure_bsp_header_register_vertex_buffers_new` 0x83754630.

### 2.3 Submission

`[read]` MCC `structure_render_pass` 0x893EA0, `structure_render_build_dynamic_triangles` 0x8938B0; HCEX 0x837C65B0.

- Each frame the visible surface indices (ascending) are turned into one dynamic uint16 triangle list (6 bytes per triangle, copied from `sbsp.surfaces`).
- Every structure pass calls the same walker with different callbacks: for each lightmap in tag order → `begin_lightmap(bitmap)` → for each material in tag order with visible surfaces → one draw of that material's visible triangle run → `end_lightmap`.
- The lightmap texture handed to `begin_lightmap` is `bitmap_group_try_and_get_bitmap(sbsp.lightmap bitmaps, lightmaps[i].bitmap)`, or null when the group index is −1 or the bitmap index is out of range.
- Per material: skipped if `!breakable_surface_extant(material.breakable surface)`; if `shader_type_is_transparent(shader type)` it goes to the pass's transparent callback (only the transparent pass has one), else to the opaque callback. So opaque passes never see transparent materials and vice versa.
- Assert if surfaces remain after the last material: "there are more surfaces than materials that reference them, stupid."
- A previewer without visibility can draw each material's whole surface range, in tag order `[inferred]`.

### 2.4 Shader types on structure

Shader type = word at shader +36 (a pad in the tag; set at load `[inferred]`). `[read]` MCC `shader_type_is_transparent` 0x875ED0: types 1 and 5..11 are transparent. Lightmapped types are 3, 4, 9 `[read]` HCEX `shader_type_is_lightmapped` 0x837558E8.

| Type | Group | Kit structure materials `[tag]` | In lit lightmaps | In the `−1` lightmap |
|---|---|---|---|---|
| 3 | `shader_environment` (senv) | 11538 | 11477 | 61 (only in the five sbsps with no lightmap group) |
| 5 | `shader_transparent_generic` (sotr) | 3040 | 0 | 3040 |
| 6 | `shader_transparent_chicago` (schi) | 904 | 0 | 904 |
| 7 | `shader_transparent_chicago_extended` (scex) | 15 | 0 | 15 |
| 8 | `shader_transparent_water` (swat) | 26 | 0 | 26 |
| 9 | `shader_transparent_glass` (sgla) | 883 | 766 | 117 |
| 10, 11 | meter, plasma | 0 | | |

No `shader_model`, meter or plasma shader is referenced by any kit structure material (survey of all 96 sbsps).

### 2.5 Lightmap pass (opaque, first)

`[read]` MCC `_rasterizer_environment_lightmaps_begin` 0x84C0D0, `_rasterizer_environment_lightmap_begin` 0x84B700, `_rasterizer_environment_lightmap_draw` 0x84B7E0.

State: cull CCW, colour write RGBA, blend off, alpha ref 127, depth test on GE, **depth write on**, fog off. Alpha test on only when `shader_environment.flags` bit 0 (`alpha-tested`).

Samplers: 0 wrap/linear; 1 wrap, point if `shader_environment` flags@384 bit 0 (`unfiltered`) else linear; 2 clamp/linear; 3 clamp/linear.

Pixel shader choice: effect index = `(lightmap texture is null ? 1 : 0) + (self-illumination map == −1 ? 2 : 0)`:

| Index | `fx/` file | When |
|---|---|---|
| 0 | `env_lm_normal.psh` | Lightmap + self-illumination map |
| 1 | `env_lm_no_lightmap.psh` | No lightmap, self-illumination map |
| 2 | `env_lm_no_illumination.psh` | Lightmap, no self-illumination map |
| 3 | `env_lm_no_illumination_no_lightmap.psh` | Neither |

Vertex shader 13 `vsh/environment_lightmap.vsh`; declaration 2 (stream 0 = rendered vertices, stream 1 = lightmap vertices). With no lightmap texture, stream 1 is bound to the rendered-vertex buffer again (its values are then meaningless but unused).

Textures:

| Stage | Texture |
|---|---|
| 0 | `bump map` (ref @296), unless flags bit 1 (`bump map is specular mask`), then none → default 2D "vector" texture |
| 1 | self-illumination `map` (ref @596) |
| 2 | the lightmap bitmap, or a default texture |
| 3 | `globals.rasterizer data[0].vector normalization` cube map |

A missing texture falls back to `rasterizer data.default 2D/3D/cube map`, bitmap index = the usage argument (0..3) `[read]` MCC `rasterizer_set_texture` 0x840EF0. The meaning of the four indices (additive, multiplicative, detail, vector) is `[inferred]`; `rasterizer\default 2d.bitmap` has 4 × 4×4 bitmaps `[tag]`.

Vertex constants (register map `[src]` `vsh/rasterizer_dx9_vsh_constants.h`): c0–c5 view-projection/eye, c6–c9 fog (5.3), c10 = (bump scale u, bump scale v, self-illumination `map scale`, ·), c11/c12 = base-map transform rows = identity plus the animated uv offset (`shader_environment_get_base_map_animation` MCC 0x8753A0: `function(u-animation function, time/period) × scale`, same for v).

Pixel constants `[read]` (order matches the `cbuffer` in the source):
- `c_material_color` = `material color` (@268), alpha 1.
- Variant 0 only: `c_plasma_animation` = plasma function value p in xyz and 0.5 − p in w; `c_primary_color` = lerp(off, on, primary function value); `c_secondary_color` likewise; `c_plasma_on_color`; `c_plasma_off_color`. Function value = `periodic_function(function, (phase + time)/period)`.
- `c_alpha_ref` = 127/255 + 0.001 when alpha test is on, else 0.
- `c_bump_attenuation_blending_v2` = 1 if flags bit 3 (`use variant 2 for calculation bump attention`), else 0. No kit structure shader sets it `[tag]`.
- `c_lightmap_incident_radiosity_enabled` = a global toggle, default 1.
- `c_debug_lightmap_ambient` = 0 in normal play (alpha 1 only in debug lightmap modes 2/3).

### 2.6 Diffuse texture pass

`[read]` MCC `_rasterizer_environment_diffuse_textures_begin` 0x8489C0, `rasterizer_environment_diffuse_texture_draw_pp` 0x848BC0.

State: cull CCW; colour write RGB + alpha (alpha on by default); blend on, **src DESTCOLOR, dest ZERO**; alpha test off; depth test **EQUAL**, depth write off. Sampler 0 (base map): wrap, mag linear, min **anisotropic, max anisotropy 8**, mip linear. Samplers 1–3: wrap, linear.

Effect index = `5 + micro_fn + 3 × (detail_fn + 3 × type)` → `fx/env_tex_<type>_<detail>_<micro>.psh`:
- `<type>` from `shader_environment.type` (@42): 0 `normal`, 1 `blended`, 2 `spec_mask`.
- `<detail>` from `detail map function` (@176), `<micro>` from `micro detail map function` (@244): 0 `bias_mul` (double/biased multiply), 1 `mul`, 2 `bias_add`.

Vertex shader `vsh/environment_texture.vsh`, declaration 0.

Textures: 0 `base map` (@136), 1 `primary detail map` (@184), 2 `secondary detail map` (@204), 3 `micro detail map` (@252).

Vertex constants: c10 = (primary scale u, v, secondary scale u, v); c11 = (1, 0, micro scale u, u offset); c12 = (0, 1, micro scale v, v offset). If flags@108 bit 0 (`rescale detail maps`), each scale is multiplied by base-map size ÷ that detail map's size (per axis), using the bitmaps actually bound.

Output `[src]` (normal type): detail = lerp(t2, t1, t2.a); alpha = lerp(t2.a, t1.a, t2.a) × t0.a × t3.a; colour = base × detail combined by the two functions. Blended type mixes by base alpha; spec-mask type keeps alpha = base alpha × micro alpha. That alpha multiplies the destination alpha left by the lightmap pass (bump-map alpha) and becomes the specular/reflection mask.

### 2.7 Specular and reflection passes

All: cull CCW, blend on, depth EQUAL, no depth write. `[read]` MCC addresses in the table.

| Pass | Enabled when | Material condition | Effect (`fx/`) | Blend |
|---|---|---|---|---|
| Specular lightmap (0x84E2B0, 0x84DF00) | normal lightmap mode, lightmap texture present | `brightness` (@656) > 0 and specular flags@636 bit 2 (`lightmap is specular`) | 43 `env_spec_lm_bumped`, or 42 `env_spec_lm_flat` when `bump map is specular mask` | DESTALPHA, ONE; alpha test ref 0 |
| Reflection lightmap mask (0x84CC20, 0x84C950) | as above | (`perpendicular brightness` @756 > 0 or `parallel brightness` @760 > 0) and `lightmap brightness scale` (@724) < 1 | 36 `env_reflection_lm_mask` | alpha only; DESTALPHA, ZERO |
| Mirror reflection (0x84D160, 0x84CD60) | a mirror view was rendered this frame, target 1 | reflection flags@720 bit 0 (`dynamic mirror`) and a brightness > 0 | 38 `env_reflection_mirror_flat`, 39 `..._flat_specular` with `bump map is specular mask`; texture 3 = target 2 | DESTALPHA, ONE |
| Reflection (0x84C720, 0x84C240) | always | a brightness > 0 and `reflection cube map` (@804) present | by reflection `type` (@722): 0 → 32 `env_reflection_bumped`; 1 → 33 `env_reflection_flat` (34 `..._flat_specular` with `bump map is specular mask`); 2 → 35 `env_reflection_radiosity`. Types 0/2 fall back to flat when there is no bump map or it is the specular mask | DESTALPHA, ONE |

Specular lightmap brightness multiplier: 4 with specular flags bit 0 (`overbright`), else 2. Pixel constants are brightness, `perpendicular color`, `parallel color`; their exact register order was not pinned down (13).

### 2.8 One-pass equivalent for an opaque environment surface

From the blend states above `[inferred]`:

```
L   = lightmap_pass_rgb                      (3.2)
T   = diffuse_texture_rgb                    (2.6)
rgb = L * T + (specular_lightmap + reflection) * mask
mask = bump_map_alpha * diffuse_alpha [* reflection lightmap mask]
then fog: rgb = fog_rgb + rgb * (1 - fog_alpha)   (5.4)
```

Dynamic lights (pass 8) add into L before the multiply and are round 2.

### 2.9 Breakable surfaces

`[read]` MCC `breakable_surface_extant` 0x813900: a material with `breakable surface = −1` always draws; otherwise it draws only while bit `index` of the breakable-surface state bit vector is set (max 256 per map). A previewer draws them all (unbroken state) `[inferred]`. Kit: 32 sbsps have materials with a breakable surface: a30_a (3), most b40/c40 bsps (up to 29), the c10 interiors (24–32), c20_1..3, d40b, prisoner `[tag]`.

### 2.10 Visibility that changes what is drawn

Only these, all from the **camera's cluster** (4.2, 5, 9): visible sky index and whether a sky model draws; atmospheric fog source (indoor/outdoor); planar fog; weather; lens-flare markers of each rendered cluster; decals of each rendered cluster; the mirror in view. The PVS/portal walk itself only culls.

## 3. Lightmaps

### 3.1 Data

- `sbsp.lightmap bitmaps` → one bitmap group; `lightmaps[i].bitmap` is the bitmap index in that group `[read]` MCC 0x893EA0.
- Kit formats `[tag]`: a30_a (campaign, 32 bitmaps), bloodgulch (multiplayer, 15), b30a (26), chillout (9): group `type` 2D textures, `format` 16-bit color, `usage` light map; every bitmap is `r5g6b5`, power-of-two, `mipmap count` 0, sizes 8×8 up to 512×512. Bitmap count = lightmap count − 1 (the `−1` element has none).
- Sampled clamp/linear (stage 2).

### 3.2 Combination (`fx/env_lm_*.psh`, `main`) `[src]`

```
bump   = tex0(uv * bump_scale)              rgb = tangent-space normal, a = alpha-test value
lm     = tex2(lightmap_uv).rgb
n      = cube3(incident_radiosity_tangent)   normalised incident direction
att    = saturate(dot(normalize(2*bump-1), normalize(2*n-1)))
att'   = lerp(1, att, accuracy)              accuracy = saturate(|incident radiosity|^2)
rgb    = att' * material_color * lm  [+ self-illumination]     alpha = bump.a
```

- **No scale constant**: the lightmap texel is used as stored, times `material color`.
- Self-illumination (variant 0): `saturate(saturate(plasma_on*plasma + plasma_off) * illum.b + saturate(primary*illum.r + secondary*illum.g))`, with `plasma` the sharpened function of `illum.a` and the plasma animation value given in the source. It is added before the diffuse multiply, so it is also multiplied by the diffuse texture.
- Variant with flag bit 3: `att = 1 + att − dot(normalize(2*n−1), (0,0,1))`, not saturated.
- With no bump map the default vector texture gives a flat normal, so `att` = z of the incident direction.
- Alpha test is `clip(bump.a − c_alpha_ref)`: **alpha-tested environment shaders cut out by the bump map's alpha**, not the base map's. 22 of the 315 kit structure environment shaders are alpha-tested `[tag]`.

### 3.3 Directional data

- Yes: each lightmap vertex carries an incident radiosity vector (2.2). `vsh/environment_lightmap.vsh` `[src]` rotates it into tangent space `(dot(v,T), dot(v,B), dot(v,N))`, outputs its squared length as `D0.a` (saturated) and the normalised vector as `T3`.
- MCC source edit: an all-zero vector is replaced by `(0, 0, 1/65535)` so it normalises to +Z with ~zero accuracy.
- The vertex shader also computes "fake lighting" into `D0.rgb` from constants c13–c16; the MCC pixel shaders do not read `D0.rgb` `[src]`.

### 3.4 Material with no lightmap

`[read]` MCC 0x84B700, 0x84B7E0 + `[src]`:
- Null lightmap texture → variants 1/3: `rgb = material_color + att' * material_color` (between 1× and 2× material colour), no lightmap sample, then the diffuse multiply as usual.
- If the sbsp has no lightmap group at all, `structure_render_lightmaps` also sets lightmap mode 1 for the pass, which only loads the fake-light vertex constants (unused by the pixel shaders).
- In shipped tags this path is reached only by the 61 `shader_environment` materials of the five lightmap-less sbsps; every other `−1` material is transparent and never enters this pass.

### 3.5 MCC against Xbox/PC

- MCC-only in the HLSL: `c_bump_attenuation_blending_v2`, `c_lightmap_incident_radiosity_enabled`, `c_debug_lightmap_ambient`, the zero-vector fix `[src]`. With default globals and shipped tags they reduce to the classic formula above.
- HCEX's own lightmap draw (`_rasterizer_environment_lightmap_draw_pp` 0x8378F010) was dumped but not compared line by line.
- No lightmap gamma, exposure or HDR scale exists in the MCC path read here.

## 4. Sky

### 4.1 Tags

`sky` (208 bytes) `[tag]`:

| Offset | Field |
|---|---|
| 0 | `model` (gbxmodel) |
| 16 | `animation_graph` |
| 56, 68 | `indoor ambient radiosity color`, `power` |
| 72, 84 | `outdoor ambient radiosity color`, `power` |
| 88, 108, 112, 116 | `outdoor fog color`, `maximum density`, `start distance`, `opaque distance` |
| 120, 140, 144, 148 | `indoor fog color`, `maximum density`, `start distance`, `opaque distance` |
| 152 | `indoor fog screen` (fog tag) |
| 172 | `shader functions` (36 bytes: global function name) |
| 184 | `animations` (36 bytes: `animation index`, `period` seconds) |
| 196 | `lights` (116 bytes: `lens flare`, `lens flare marker name`, flags {affects exteriors, affects interiors}, `color`, `power`, `test distance`, `direction` (yaw, pitch), `diameter`) |

Kit `[tag]` (37 skies): 6 have no model (b40/c40 snowy, c10 swamp, c20 interior, chillout, digsite quagmire); 1 is animated (`sky\sky_x10\space_x10`, animation 0, period 200 s); none has an `indoor fog screen`; none has shader functions; lights 0–7 each, all with an empty marker name; all 31 sky models use only transparent shaders (sotr 99, schi 69, swat 4, scex 3).

`scenario.skies` (offset 48, 16-byte elements: one sky ref). Kit scenarios have 0–5 skies `[tag]`.

### 4.2 Which sky

`[read]` MCC `structure_visibility_find_camera` 0x896040, HCEX 0x837C4680:
- camera leaf = BSP leaf of the camera position (if outside, the last valid leaf is reused);
- `render.cluster_index` = `leaves[leaf].cluster`;
- `render.visible_sky_index` = `clusters[cluster].sky` (short at +0; −1 = no sky visible, "indoor"). Kit clusters `[tag]`: −1 on 2047, sky 0 on 1258, skies 1–4 on 174;
- `render.visible_sky_model` = that sky exists and has a model.

`scenario_get_sky(i)` `[read]` MCC 0x870CC0 = `scenario.skies[i]` or null.

### 4.3 Drawing the sky

`[read]` MCC `render_sky` 0x831FC0, HCEX 0x837EB8C0:
- Drawn only when `visible_sky_model`. First thing in the scene.
- Node orientations: model defaults; then for each `sky.animations[i]` with a valid index and non-zero period whose animation node count equals the model's: `phase[i] = fmod(phase[i] + frame_dt/period, 1)`, frame = `frame_count × phase[i]`, applied as an overlay.
- All `shader functions` values are set to 1.0.
- **Transform**: uniform scale `1/1024` (0.0009765625), translation `camera_position × 0.99902344` (= 1 − 1/1024). So `p' = camera + (p − camera)/1024`: the sky is world-anchored with 1/1024 parallax.
- Rendered through the ordinary model path (`rasterizer_models_begin(sky=1)`, `render_model`, flag bit 0 set) with white lighting. Flag bit 0 expands to geometry flags `0x1F` `[read]` MCC `render_model` 0x7DC9B0. In `rasterizer_transparent_geometry_group_draw` MCC 0x85F3B0: bit 1 = draw now instead of queueing; bit 3 = **depth test disabled** (`ZENABLE = 0`) and, on the primary target, frustum z set to (0.00390625, 4096).
- Net effect for shipped skies (all-transparent shaders): each part draws immediately, in model part order, with no depth test or write, each with its own shader's blend. Opaque `shader_model` sky parts would take the normal model path; none ship, and that path's sky handling was not traced.

### 4.4 Sky lights

- Lens flares `[read]` MCC 0x831FC0: for each light with a `lens flare`: direction = normalised (marker position − camera) if `lens flare marker name` is set and found in the model, else the vector from `direction`; flare position = camera + direction × 1023.875; queued with `lights_queue_lens_flare`, white, scale 1.
- Inputs listed for round 2: `indoor/outdoor ambient radiosity color/power`, per-light `flags`, `color`, `power`, `test distance`, `direction`, `diameter`. Where they are consumed at run time was not traced this round.

## 5. Fog and atmosphere

### 5.1 Atmospheric fog source

`[read]` MCC `scenario_get_atmospheric_fog` 0x8707E0, HCEX 0x83704320.

- Sky used = `scenario.skies[visible_sky_index]`, or `skies[0]` when the visible sky index is −1.
- Parameter block = **outdoor** fog fields (sky +88) when a sky is visible, **indoor** fog fields (sky +120) when not: colour (+0), maximum density (+20), start distance (+24), opaque distance (+28).
- Fog-screen external intensity target = 1 when indoor and `skies[0].indoor fog screen` exists, else 0.
- Per player the values are eased by camera travel: if the camera moved ≥ 15 world units since last frame, or there is no previous state, or either opaque distance is 0, snap; otherwise distances move by at most the distance travelled and density/colour/intensity by at most 0.05 × that distance. A previewer should snap `[inferred]`.
- Output: opaque distance 0 stays 0 (no fog); otherwise `max(opaque, start + 0.0001)`.

### 5.2 Planar fog source

`[read]` MCC `structure_get_planar_fog` 0x8977E0, `structure_get_planar_fog_definition_index` 0x8979B0; HCEX 0x83744B38, 0x83744A38.

`clusters[c].fog` (short at +2):

| Value | Meaning |
|---|---|
| −1 | No planar fog. If the scenario's sky 0 has an `indoor fog screen`, that fog tag supplies fog-screen settings only |
| bit 15 set | Low 15 bits = `fog planes` index. Region = `fog planes[i].front region`. Planar mode 1; plane = `fog planes[i].plane` |
| ≥ 0 | `fog regions` index directly. Planar mode 2: the whole cluster is inside the fog, no plane |

Then `fog regions[r].fog palette` (short at +36) → `fog palette[p].fog` (ref at +32). From the `fog` tag: `color` (@120), `maximum density` (@88), `opaque distance` (@96), `opaque depth` (@104), `flags` (@0: is water, atmosphere dominant, fog screen only), and the fog-screen block starting at @132.

Kit `[tag]`: over 3479 clusters the fog value is −1 (2573), 0x8000/0x8001/0x8002 (fog planes 0/1/2: 680/150/10) and, only in d40e, 0 (66 clusters in mode 2). 28 sbsps have fog planes. 18 fog tags; 11 have fog-screen layers.

### 5.3 Fog constants

`render_player_frame` `[read]` MCC 0x826C30:
- indoor (no visible sky) and atmospheric opaque distance ≠ 0: planar opaque distance is capped to it;
- atmospheric max density == 1 and opaque distance ≠ 0: `z_far = min(z_far, atmospheric opaque distance)`;
- planar mode 2 and planar opaque distance ≠ 0: `z_far = min(z_far, planar opaque distance)`;
- if `z_far <= z_near`: `z_far = z_near + 0.01` (logs "something is wrong with the fog in the sky tag or the fog tag").

`_rasterizer_window_set_fog` `[read]` MCC 0x83F4D0 (E = eye, F = camera forward):
- atmospheric max density ≤ 0 → 1; planar max density ≤ 0 → 1 ("0 defaults to 1").
- No atmospheric fog (opaque distance 0): density 0, start = z_far, end = 2·z_far.
- No planar fog (mode 0, or fog flag `fog screen only`): planar density 0, plane = (F, F·E), opaque distance = depth = 1, colour white.
- Mode 2: plane = (F, F·E + z_far), opaque depth = 1 (everything fully deep).

| Register | Name in source | Value |
|---|---|---|
| c6 | `C_ATMOSPHERIC_FOG_GRADIENT` | (F, −(start + F·E)) / (end − start) → dot with position = (view depth − start)/(end − start) |
| c7 | `C_PLANAR_FOG_GRADIENT1` | (−N, d) / opaque depth → depth below the plane ÷ opaque depth |
| c8 | `C_PLANAR_FOG_GRADIENT2` | (F, −F·E) / planar opaque distance → view depth ÷ opaque distance |
| c9 | max densities | (atmospheric max density, planar eye density = clamp01(−(N·E − d)/opaque depth), planar max density, 3.0) — all clamped to [0,1] |

Every world and model vertex shader reads c6–c9 `[src]`.

### 5.4 Fog on opaque structure: a separate pass

`[read]` MCC `_rasterizer_environment_fog_begin` 0x849030, `_rasterizer_environment_fog_draw` 0x849330; shaders `vsh/environment_fog.vsh`, `fx/env_fog.psh` `[src]`.

- Redraws visible opaque structure: cull CCW, RGB only, blend **ONE, INVSRCALPHA**, alpha test > 0, depth EQUAL, no depth write.
- Textures: 0 = `rasterizer data.atmospheric fog density` (16×16 `ay8`), 1 = `planar fog density` (16×16 `a8y8`), both clamp/linear `[tag]`.
- Vertex shader: `T0 = (dot(P, c6), 0)`, `T1 = (dot(P, c8), dot(P, c7))`.
- Let `e = N·E − d` (eye height above the fog plane), `blend = clamp01(e / atmospheric opaque distance)`, forced to 1 when the fog tag has `atmosphere dominant`; `eye = clamp01(−e / planar opaque depth)`.

| Pixel constant | Value |
|---|---|
| c0 | rgb = atmospheric max density, a = blend × atmospheric max density |
| c1 | rgb = (1 − eye) × planar max density, a = eye × planar max density |
| c2 | rgb = atmospheric colour, a = blend |
| c3 | rgb = planar colour, a = 1 − blend |

```
Af = c0.b * tex0(T0).a
Pf = c1.b * tex1(T1).a + c1.a * tex1(T1).b
rgb = sat(c2.rgb*Af) * (1 - sat(c3.a*Pf)) + sat(c3.rgb*Pf) * (1 - sat(c2.a*Af))
a   = 1 - sat((1-Af)*(1-Pf))          clip(a <= 0.001)
```

The density curves are the two lookup textures, not a formula; sample them.

### 5.5 Fog on everything else

Transparent surfaces and objects fog inside their own vertex/pixel shaders from c6–c9 (`C_ATMOSPHERIC_FOG_MAXIMUM_DENSITY` etc. are marked "used for vertex fog only" in the header) `[src]`. Not traced per shader this round.

### 5.6 Fog screen

`[read]` MCC `structure_render_fog_screen` 0x893D30 (two sub-passes, `rasterizer_environment_fog_screen_begin(0)` then `(1)`), `_rasterizer_environment_fog_screen_begin` 0x849640 (700 lines, skimmed only).

- Source block: `fog` tag @132: `flags` {no environment multipass, no model multipass, no texture-based falloff}, `layer count` [0,4], `distance gradient`, `density gradient`, `start distance from fog plane`, `color`, rotation/strafing/zoom multipliers, `map`, `map scale`, `animation period`, wind fields.
- Asserts `local_fog_eye_density > 0`: it runs only when the camera is in the fog.
- Sub-pass 0 writes a fog factor into destination alpha only (colour write = alpha), redrawing structure with `vsh/environment_fog_screen.vsh` and models with `model_fog_screen.vsh`, pixel shaders `psh/fog.psh` / `psh/fog_akill.psh`. Sub-pass 1 draws up to 4 animated, wind-scrolled layers of the fog `map`.
- The layer maths was not worked through (13).

## 6. Level inputs the rest of the frame reads (list)

| Source | Fields | Read by |
|---|---|---|
| Camera cluster | `sky`, `fog`, `weather`, `first lens flare marker index`/`count`, `mirrors` | 4.2, 5.2, 9 |
| `render.fog` (80 bytes: flags, atmospheric colour/max density/min/max distance, planar mode, plane, planar colour/max density/max distance/max depth, screen pointer, screen external intensity) | all | c6–c9 for every shader; clear colour; `z_far` |
| `scenario.flags` (@62) | bit 0 `cortana hack` (flagged transparent groups sort last), bit 2 `color correction (ntsc->srgb)` | 8.2, 7 |
| `scenario.skies`, `scenario.structure bsps` | | 4, 10 |
| `sky` | ambient radiosity, lights | Object lighting (R2) |
| sbsp material lighting (ambient, 2 distant lights, reflection tint, shadow) | | Transparent structure surfaces (8.1); object lighting source (R2, not traced) |
| `globals.rasterizer data[0]` | `vector normalization`, `atmospheric fog density`, `planar fog density`, `default 2D/3D/cube map`, `distance attenuation`, `linear corner fade`, `glow` | 2.5, 5.4, defaults |
| Game time (ticks/30 + dt) | | Shader animation, sky animation phase uses frame dt |

## 7. Whole-picture effects

- **Colour correction blit** `[read]` MCC `_rasterizer_windows_end` 0x83F9B0, `rasterizer_dx11_color_correction_blit` 0x855D60; `psh/color_correction.psh` `[src]`. Constant `c.x` = 1 if `scenario.flags` bit 2, else 0. `c.x = 0` → passthrough; `c.x = 1` → `corr_22`: `pow(ntsc_to_rgb_lin(x), 1/2.2)` with `ntsc_to_rgb_lin` = `pow(x, 2.2)` then the two 3×3 matrices in the file. Modes 2 and 3 exist in the shader but the code only ever sends 0 or 1. Point-sampled, no blend.
- **No kit scenario sets that flag** `[tag]` (59 scenarios: flags are 0, or 1 on d40 and x70). So shipped levels get the passthrough.
- **No bloom, tone map or gamma pass** in the path read: the string search for "bloom" found nothing; "gamma" appears only in UI option text. `sun_glow_convolve`/`sun_glow_draw` effects exist for lens-flare sun glow (R2).
- Screen flash (pass 25) and `screen_effect` (cinematic filters, scripted) are gameplay-driven, not level data.

## 8. Transparent world surfaces

### 8.1 Submission

`[read]` MCC `_rasterizer_environment_transparent_geometry_submit` 0x84E4C0, HCEX 0x837A8398. One group per visible transparent material:
- shader, `shader permutation`, triangle run, vertex buffers, **lightmap bitmap of its lightmap element** (null in the `−1` element);
- `z_sort = −dot(camera forward, centroid − camera position)` from `material.centroid`;
- plane = `material.plane` when flag `coplanar`, else zero;
- a 116-byte copy of the material lighting (ambient colour onward);
- fog-plane offset vector when flag `fog plane` (always zero: the code multiplies it by 0.0);
- decal-flagged shaders get geometry flags 7;
- water (type 8): marks water visible for the window; water with shader flag bit 3 (`draw before fog`) is drawn immediately (before pass 15) and marked done.

Kit `[tag]`: the centroid is filled for transparent materials but not always (bloodgulch: 42 of its 44 transparent materials have one, 2 are (0,0,0); its 35 environment materials are all zero). The game sorts with whatever is stored.

### 8.2 Sort and draw

`[read]` MCC `rasterizer_transparent_geometry_draw` 0x83D980, comparator 0x83D720. One sort over **all** queued groups (structure and object), then two draws.

Comparator, first rule that decides:
1. generic/chicago/chicago-extended shaders with flag `draw before water` first;
2. water shaders next;
3. first-person groups last among the rest;
4. `z_sort` ascending = farthest first;
5. submission order;
6. finally, groups with the cortana-hack byte after those without.

`draw(1)` (pass 18) draws from the front of the sorted list while the shader is water or "draw before water", then stops; `draw(0)` (pass 21) continues with the rest. Default state per group: depth test GE, depth write off; decal shaders get a depth bias.

### 8.3 Per shader type on structure

`[read]` MCC `rasterizer_transparent_geometry_group_draw` 0x85F3B0 dispatches by type: 5 → `rasterizer_dx9_transparent_generic_draw` 0x71C210, 6 → chicago 0x85DF50, 7 → chicago extended 0x85E9A0, 8 water, 9 glass, 10 meter, 11 plasma.

| Shader | On kit structure | Different from the same shader on an object |
|---|---|---|
| generic (sotr) | 3040 materials, the most common | Environment vertex format (2.2) and the non-`_m` vertex shaders (`vsh/transparent_generic*.vsh`): world-space positions, no node transforms. Lighting comes from the material's lighting block (matters with `transparent lit`). **HCEX's group draw has no case for type 5**; MCC draws it with run-time compiled pixel shaders (`fx/transparent_generic_shader.psh`, cached by key) |
| chicago, chicago extended | 904 + 15 | As above |
| water (swat) | 26 materials in 9 sbsps (a30_a 1, b30a 1, c10_exteriora 3, c10_exteriorb 4, d20_exterior 2, beavercreek 1, deathisland 2, digsite spasm 2, digsite swampthing 10) | Material flags: `coplanar` + `fog plane` on 7 (b30a 1, d20_exterior 2, deathisland 2, spasm 2), `coplanar` only on 18, none on 1; no other shader type carries `fog plane`. Effects `transparent_water_opacity`, `transparent_water_reflection`, plus a per-frame bump target built by `transparent_water_bumpmap_convolution`. Reflection samples the shader's `reflection map`; no mirror render. Draw code not read (HCEX `rasterizer_water_draw_pp` 0x83787EE0 dumped only) |
| glass (sgla) | 883; 766 in lit lightmaps | Passes tint, reflection, diffuse. **Diffuse uses the lightmap**: with a lightmap the declaration is 2 (lightmap vertex stream) and texture 2 is the lightmap, vertex shader `transparent_glass_diffuse_light` `[read]` HCEX `rasterizer_glass_draw_diffuse_pp` 0x8378E410 (alpha blend); tint multiplies the background (`rasterizer_glass_draw_tint_pp` 0x8378D978). Reflection type 2 (`dynamic mirror`) samples the mirror target. MCC glass code not separately read |
| meter, plasma | none | |

## 9. Structure-attached visuals

### 9.1 Lens flares

`[read]` MCC `rasterizer_lens_flare_submit_for_cluster` 0x839B60 (called from `lights_preprocess_scene` 0x7FB590), HCEX 0x83792628.
- `sbsp.lens flares` (16 bytes: lens flare ref). `sbsp.lens flare markers` (16 bytes: position float3, direction i/j/k as signed bytes, lens flare index byte).
- For each rendered cluster: markers `[first lens flare marker index, + lens flare marker count)` (cluster +64, +66); direction = bytes × (1/127), normalised; up = any perpendicular; submitted with white colour, then occlusion-tested (pass 6) and drawn (pass 23).
- The markers are baked into the tag by the tools from `shader_environment.lens flare` + `lens flare spacing` (and the chicago equivalents) `[inferred]`; 15 kit structure environment shaders carry a lens flare. Kit: 11 distinct lens flare tags on structure; up to 4616 markers (d40h) `[tag]`.

### 9.2 Mirrors

`[read]` MCC `render_player_frame` 0x826C30: only with a single window and when `structure_visibility_find_mirror` finds one in view: the camera is mirrored (`render_camera_mirror`), and the whole scene is rendered first into target 2 with `render_window(−1, …, target 2)`; the main view then samples it in the mirror reflection pass (2.7) or glass mirror reflection.
- `clusters[c].mirrors` (64 bytes: `plane`, `shader` ref @36, `vertices`).
- `shader_is_mirror` `[read]` HCEX 0x83755798: environment shader with reflection flag `dynamic mirror`, or glass with reflection type 2.
- Kit `[tag]`: mirrors only in b30a (8), b30b (8), b40_c (1), c40_c (1), digsite spasm (1).

### 9.3 Detail objects

- `sbsp.detail objects[0]` (64 bytes) `[tag]`: `cells` (32 bytes: cell x/y/z shorts, offset z, valid layers flags, start index, count index), `instances` (6 bytes: position x/y/z bytes, data byte, colour short), `counts` (2 bytes), `z reference vectors` (16 bytes). a30_a: 282 cells, 89233 instances. Every non-empty kit sbsp has the block.
- Types come from `scenario.detail object collection palette` (@960).
- Drawn at pass 20 by `structure_render_detail_objects` MCC 0x891C10 through `vsh/detail_object_type0/1.vsh`. The cell/instance decode was not read this round.

### 9.4 Weather and wind

`[read]` HCEX `weather_particle_systems_render` 0x8373D838, `scenario_location_underwater` 0x83704828, `weather_polyhedra_find` 0x8373C750, `scenario_get_current_from_weather_palette` 0x837C2020. MCC equivalent 0x531430 sits at the same place in the frame but was not read.
- Palette index: the fog region containing the camera, if any, gives `fog regions[r].weather palette` (and "underwater" when its fog tag has `is water`); otherwise `clusters[c].weather` (short at +8).
- `weather palette[i]` (240 bytes): `particle system` (weather_particle_system ref @32), `wind` (ref @128), `wind direction`, `wind magnitude`, scale function names.
- One weather system per player; recreated when the palette entry's particle system changes.
- `weather polyhedra` (bounding sphere + up to 16 planes): up to 8 within range are collected to keep particles out of sheltered volumes.
- Kit `[tag]`: particle systems `levels\b40\snow`, `levels\c40\c40_snow`, `levels\c10\swamp bugs and rain`, `levels\b30\water debris`; most palette entries are wind only. Polyhedra in b40/c40 (10–23) and c10 exteriors (1).

### 9.5 Decals

- `scenario.decals` (16 bytes: decal palette index, yaw, pitch bytes, position) + `scenario.decal palette`; `sbsp.runtime decals` (16 opaque bytes each). Both exist in loose tags `[tag]` (a30: 117 scenario decals; a30_a: 33 runtime decals).
- Drawn per rendered cluster by layer (passes 9, 11, 19).
- How runtime decals relate to scenario decals, and the draw code (`structure_runtime_decals.c`, `rasterizer_dx9_decals.c`), were not read (13).

### 9.6 Others

- `sbsp.markers` (60 bytes: name, rotation, position): present in 55 kit sbsps `[tag]`; no render function read this round touches them.
- Fog planes: 5.2. `fog planes[i].vertices` are not drawn by anything read here.
- Background sound, sound environment, pathfinding: ignored.

## 10. Multiple BSPs

- `scenario.structure bsps` (@1444, 32 bytes: sbsp ref @16). Kit: 1 per multiplayer level, up to 13 per campaign level `[tag]`.
- `scenario_switch_structure_bsp(index)` `[read]` HCEX 0x83703AA0: disconnects, **unloads the current sbsp**, loads the new one, sets the single `global_structure_bsp`, reconnects. Every structure pass reads that one global (MCC `global_structure_bsp_get` 0x8703E0). **Only one BSP is loaded and drawn at a time.**
- Switching: scripts, or `scenario.bsp switch trigger volumes` (@924, 8 bytes: `trigger volume`, `source`, `destination`). `[read]` MCC players update 0x59E6E0: when a player's unit is inside the trigger volume of an entry, `main_switch_structure_bsp(destination)` is requested. That `source` must equal the current BSP index is `[inferred]` (the decompile reuses a variable there).
- Kit: only `levels\d40\d40` has trigger entries (13) `[tag]`; other levels switch by script.
- `clusters[c].transition structure bsp` (@10) was not traced.

## 11. What loose tags lack

The MCC tag build renders from loose tags, so nothing drawn here is cache-only. What it computes at load (a previewer must do the same):

| Item | Rule | Evidence |
|---|---|---|
| Structure vertex buffers | Built from `uncompressed vertices` (2.2); type words and pointers in the tag are stale | `[read]` MCC 0x8905B0; `[tag]` type words `(0,0,0,0)`/`(0,0,0x0200,0)` |
| `shader_environment` defaults when 0 | `primary/secondary/micro detail map scale` → 1; `material color` (0,0,0) → white; `bump map scale` → 1; self-illumination `map scale` → 1; primary/secondary/plasma `animation period` → 1; u/v-animation `period` and `scale` → 1; perpendicular/parallel brightness clamped to [0,1] | `[read]` MCC `shader_environment_postprocess` 0x874AD0 |
| Run-time bump scale (pad @312, 316) | = `bump map scale` for both axes. With flags@108 bit 1 (`rescale bump map`) the code multiplies by a size ratio, but **both sizes are read from the bump map**, so the ratio is 1: the flag does nothing in MCC | `[read]` MCC 0x874D34–0x874D45 (both block lookups push the same pointer) |
| Shader type (pad @36) | Group → type number (2.4) | `[inferred]` |
| Fog densities 0 → 1 | At `_rasterizer_window_set_fog`, each frame | `[read]` MCC 0x83F4D0 |
| Fog tag pad @4 | Multiplied by 0.0 where used; ignore | `[read]` MCC 0x8977E0 |

Already baked into the loose sbsp by the tools (present in kit tags): lightmap vertices and incident radiosity, lens flare markers, detail object cells, runtime decals, cluster sky/fog/weather, subclusters, mirrors, material lighting.

## 12. Shader source map

Tables in the binary `[read]` MCC: effects 0xC553D0 (138 entries, `rasterizer_dx9_shader_effect_get` 0x85B000; name → `fx/<name>.psh`), vertex shaders 0xC55C98 (65 entries; `vsh/<name>.vsh`), fixed pixel shaders 0xC3F848 (8 entries; `psh/<name>.psh`, compiled `main`/`ps_5_0`): black, white, diffuse, modulate, fog, fog_akill, fog_screen, color_correction.

| Pass | Vertex shader | Pixel shader | Picked by |
|---|---|---|---|
| Lightmap | `environment_lightmap` (13) | `env_lm_normal`, `env_lm_no_lightmap`, `env_lm_no_illumination`, `env_lm_no_illumination_no_lightmap` (0–3) | 2.5 |
| Diffuse texture | `environment_texture` (23) | `env_tex_{normal,blended,spec_mask}_{bias_mul,mul,bias_add}_{bias_mul,mul,bias_add}` (5–31) | 2.6 |
| Specular lightmap | `environment_specular_lightmap` (22) | `env_spec_lm_flat` (42), `env_spec_lm_bumped` (43) | 2.7 |
| Reflection lightmap mask | `environment_reflection_lightmap_mask` (16) | `env_reflection_lm_mask` (36) | 2.7 |
| Mirror reflection | `environment_reflection_mirror` (17) | `env_reflection_mirror_flat` (38), `..._flat_specular` (39); `..._bumped` (37) exists | 2.7 |
| Reflection | `environment_reflection_bumped/flat/radiosity` (14, 15, 18) | `env_reflection_bumped` (32), `_flat` (33), `_flat_specular` (34), `_radiosity` (35) | 2.7 |
| Fog | `environment_fog` (11) | `env_fog` (112) | 5.4 |
| Fog screen | `environment_fog_screen` (12), `model_fog_screen` (32) | `psh/fog`, `psh/fog_akill`, `psh/fog_screen`; `screen_fog` (113) exists | 5.6 |
| Dynamic lights, shadows (R2) | `environment_diffuse_light(_ff)`, `environment_specular_light`, `environment_specular_spot_light`, `environment_shadow` | `env_diffuse_lights` (4), `env_spec_light_flat/bumped` (40, 41), `env_shadow` (47) | not read |
| Transparent | `transparent_generic*`, `transparent_glass_*`, `transparent_water_*`, `transparent_meter`, non-`_m` variants for structure | `transparent_generic`(+ run-time compiled), `transparent_glass_*`, `transparent_water_*`, chicago via `chicago_shader.psh` | 8.3 |
| Detail objects | `detail_object_type0/1` | not read | 9.3 |
| Final blit | `screen` (35) | `psh/color_correction` | 7 |

Vertex-shader numbers are read for lightmap (13), fog (11 + shader permutation, 0 for environment) and the final blit (35); the others are matched by name `[inferred]` (each effect table entry stores its vertex shader index; only entries 0–2 were dumped, all 13).

## 13. Open questions

| # | Question | What was tried |
|---|---|---|
| 1 | Fog screen layer maths (layer depth, wind scroll, density gradient, the two sub-passes' exact blend) | MCC 0x849640 skimmed for state and shader choice only; HCEX has stubs. 11 of 18 kit fog tags use it, so it matters when the camera is inside fog |
| 2 | Per-vertex fog in transparent and model shaders | Constants c6–c9 known; individual shaders not read |
| 3 | Water draw on structure (bump target, opacity/reflection passes, use of the plane) | Only the dispatch and submit rules read |
| 4 | Glass in MCC | Read in HCEX only; MCC dispatch confirmed, pass bodies not |
| 5 | Specular lightmap pixel-constant order | The MCC decompile shows a `memset` of the constant block between filling and upload; not resolved against disassembly |
| 6 | Detail object cell/instance decode and draw | Not read; block layout from the definition only |
| 7 | Decals: runtime decals vs scenario decals, vertex build, per-layer blend | Not read; only the layer order |
| 8 | Weather particle rendering in MCC | HCEX selection logic read; MCC body and the particle draw not |
| 9 | Lens flare draw and occlusion | Submit path read; draw not |
| 10 | Where sbsp `default ambient/distant light/...` and material lighting feed object lighting; sky light consumers | Not traced (round 2) |
| 11 | `shader_environment` flag `true atmospheric fog` | No consumer found in the functions read; no kit structure shader sets it |
| 12 | Opaque (`shader_model`) sky parts: depth state | No kit sky has one; path not traced |
| 13 | Meaning of the extra `render_window` argument in MCC ("camera outside the BSP": leaf lookup failed) | Seen being computed in MCC 0x826C30 and stored in the window parameters; consumer not found |
| 14 | `set_effect_ambient` (MCC 0x5CEE40), first call of the scene; reads a weapon tag and sets three globals capped at 0.75 | Purpose not established |
| 15 | Fake-light constants for lightmap mode 1 (MCC data 0xB34350–0xB34380) | Not dumped; unused by the MCC pixel shaders |
| 16 | Whether particles/contrails queue into the transparent sort or draw at pass 17 | Not read |
| 17 | `clusters[c].transition structure bsp` | Not traced |
| 18 | HCEX lightmap pass vs MCC, line by line | HCEX function dumped, not compared |
