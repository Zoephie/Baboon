# Scenario preview research

Research for drawing a `.scenario` in the Model Preview as its game draws the
level: the structure with its lightmaps, the sky and atmosphere, every placed
object with its own shaders, lighting and attachments, decorators, decals,
water, lights and effects. MCC games only: Halo CE, Halo 2, Halo 3, ODST,
Reach, Halo 4 (and Halo 2 Anniversary multiplayer where it differs from
Halo 4).

The plan that comes out of it is `docs/scenario-preview-plan.md`.

## Where the preview stands (2026-12-09)

A scenario opens in the Model Preview with a **Structure BSPs** card. Each
ticked BSP is read render-only and merged into one mesh, one region per BSP
(`src/app/model_preview/load/scenario.rs`). Nothing else of the level is
read: no lightmap, sky, fog, placed object, decorator, decal, water, light or
camera effect. A Halo 3-family BSP keeps its UVs, tangents and shader
references; Halo 2's comes through the ASS scene and Halo CE's through the JMS
one (`load/derived/sbsp.rs`).

## Method

- The engine is the truth: each rule is read from a disassembly, the
  symbolled build first for names, then confirmed in the MCC build, which is
  the one Baboon supports. Ares stands in for Halo 3 as a lead only.
- Every claim in a report is marked `[read]` (decompiled, with the function
  and address), `[tag]` (seen in kit tags, with the tag) or `[inferred]`.
- A negative says how it was counted and over what.
- Shaders are translated from source; compiled shaders are a cross-check.

## Scope of the proposals

The owner, 2026-12-09: "we're totally open to rewriting the entire thing, so
keep that in mind, no holds barred." The proposals may replace the preview's
data model, renderer and graphics backend where a level needs it, not only
build around what is there.

On the backend, the owner's view (2026-12-09): the game shader GLSL generation
already exists, so moving to wgpu comes down to what naga and WGSL accept;
blockers are expected there. `03-graphics-backend.md` tests that with the
GLSL the translators emit today.

On shaders, the owner (2026-12-09): generation will have to grow, since it
covers only object, effect and particle shader tags so far. Each round 1
report maps the world passes its game needs to their source; the plan lists
the generation work per game from those.

## Rounds

| Round | What | Reports |
| --- | --- | --- |
| 0 | What Baboon and blam-tags have today, what the kits hold, and what a rebuilt renderer could stand on | `00-baboon-current-state.md`, `01-engine-inventory.md`, `02-kit-census.md`, `03-graphics-backend.md` |
| 1 | The level itself, per game: frame order, structure, lightmaps, sky, atmosphere, water, camera effects | `1-<game>-level.md` |
| 2 | What stands in the level, per game: placements, object lighting, decorators, decals, lights, effects | `2-<game>-placed.md` |
| 3 | Gaps the first two leave, and checks of the claims the plan rests on | `3-*.md` |

## Log

- 2026-12-09: rounds 0 and 1 started.
- 2026-12-09: `00-baboon-current-state.md` in. The preview is one merged mesh
  with one skeleton and no per-draw transform, lit by one constant per frame;
  no game compiles a lightmapped entry or a world vertex type; CE and Halo 2
  BSPs lose their UVs and shaders on the way in; nothing is culled; nothing
  about a level's load or frame time has ever been measured.
- 2026-12-09: the owner opened the whole preview to a rewrite (see Scope).
  `03-graphics-backend.md` started: what OpenGL as eframe gives it and wgpu
  each allow a level renderer.
- 2026-12-09: `01-engine-inventory.md` in. blam-tags has no scenario model
  (generic field access only), no lightmap reader for any game, a native
  structure decode for Halo 3 and later only, and 8-bit bitmap decode. Kit
  tags hold all their data inline; a large BSP parses in under a second but
  peaks at 7–14 times its file size in memory. Kit BSPs carry no runtime
  decorator buffers: placements come from the scenario's `decorators` block.
- 2026-12-09: `1-odst-level.md` in. ODST draws a level as Halo 3 does but
  for: clusters lit per vertex where the lightmap says so, a per-BSP choice
  between per-pixel and per-vertex lightmaps, the instance fade drawn through
  a `stipple` entry into stencil, VISR as a post-process that only objects
  write classes for, a fifth camera-effects source, and render-method extern
  numbers that shift by one from 19 (resolve by name). `atlas_tag_test` was
  saved with 56 functions named.
- 2026-12-09: a sample of what the translators emit today was dumped through
  the harness's `h3_pass_inputs` / `h4_pass_inputs` (three templates per
  family, twenty entry names each; Halo 4: 51 material shaders): 1,196 passes
  written. For Halo 3, ODST and Reach the `shader`, `custom`, `halogram`,
  `foliage` and `terrain` families already translate `static_per_pixel` and
  `static_per_vertex` (on the skinned vertex type, the only one the hook
  asks for); `water` translates its `static_per_pixel`, `static_per_vertex`
  and `shadow_generate` but has no `water_shading` entry by that name. Halo 4
  translates `static_per_pixel`, `static_per_vertex` and the single-pass
  entries on its `world`, `rigid` and `skinned` vertex passes alike. The
  failures were entry names a family does not have, bar one parse failure in
  the `beam`, `particle` and `light_volume` families through this hook
  (`typedef float preevaluated_functions[N]`). The corpus feeds the naga test
  in `03-graphics-backend.md`.
- 2026-12-09: `1-h2-level.md` in. Halo 2 draws the lightmap tag's copy of the
  geometry, not the BSP's (swapped in when checksums match), with true-colour
  lightmaps and a per-vertex incident direction; the lightmap layer's
  implementation index is the lightmap mode; atmospheric fog is a full-screen
  pass whose nine pixel shaders exist only as compiled blobs in the exe; one
  BSP draws at a time; mirrors are not drawn in MCC. `halo2_tag_test` was
  saved with 75 functions named.
- 2026-12-09: `1-ce-level.md` in. Halo CE on MCC draws sky first (scaled
  1/1024 about the camera, depth test off), then objects, then structure in
  passes: lightmap (the only one that writes structure depth; reversed-Z),
  shadows and lights, diffuse multiply, specular and reflection, fog, then
  the transparents sorted with the objects'. It draws only the uncompressed
  vertices, 56 bytes rendered plus 20 bytes lightmap each. Lightmaps are
  r5g6b5 without mips. MCC draws `shader_transparent_generic` (the most
  common transparent type on structure), which the 360 build has no case
  for. Nothing drawn is cache-only. Left open: the fog screen layer's maths,
  water and glass on structure in MCC, detail object decode, decals, lens
  flares and weather drawing (round 3). `haloce_mcc_tag_test` was saved with
  169 functions named.
- 2026-12-09: the owner approved the Halo 2 MCC Sapien database
  (`~/Halo/halo2_mcc/sapien.exe.i64`); it is open on the bridge for Halo 2's
  round 2.
- 2026-12-09: `1-reach-level.md` in. Reach also draws the lightmap tag's
  copy of the geometry (`scenario_lightmap_bsp_data` `imported geometry`),
  the only copy with lightmap UVs, and loose tags hold it as raw vertices
  with no vertex or index buffers: the previewer builds them. Entry points
  follow the lightmap kind (per pixel, per vertex, probe), each with a
  `single_pass_*` twin used for far instances. Two lightmap bitmaps per BSP
  and one scale constant give the dual-vMF light. There is no sun shadow
  cascade. Opaque geometry is fogged by a screen pass through a 256² table;
  only transparents fog per vertex. The sky is an ordinary scenery object,
  and the sun and default probe come from its render model. Per-cluster
  atmosphere and camera-effect indices are unset in loose BSPs: the game
  copies them from the scenario at load. `reach_tag_test` was saved with
  about 40 functions named. Several bodies were read on the 360 build only
  (round 3).
- 2026-12-09: `1-h3-level.md` in (342 KB; its spine is §0.1, §1–§4, §6,
  §10–§13, the rest reference parts from five sub-investigations). Halo 3
  too draws the lightmap tag's copy of the geometry. Only `static_per_pixel`
  is rewritten per part, to `static_per_vertex`, `static_sh` or
  `static_prt_*` by the lightmap record. One BC3 array per BSP holds the
  lightmap: 8 layers of SH and 2 of dominant light, with five scales. The
  sky is a scenery object with ordinary `shader` materials, drawn in world
  space at scale 1, and supplies the default probe and the sun. Fog is
  per-vertex scattering in every lit vertex shader. Water's shading needs no
  compute or structured buffer (only its ripple shader does). Loose tags
  lack cluster atmosphere and camera-effect indices, `skya` β vectors,
  compiled `cfxs` values, cluster cubemap lists, runtime decals, decorator
  runtime data and all vertex buffers; §11 has the rebuild rules read in
  `tool.exe`. `halo3.dll` was saved with 46 functions named and `tool.exe`
  with 7; the save of `halo3.dll` also kept one function a sub-investigation
  undefined and redefined to decompile it (`0x1801C55C0`).
- 2026-12-09: `02-kit-census.md` in. One large level per game, every BSP
  at once: Halo CE `a10` 0.36 M triangles and 788 placements; Halo 2 `07a`
  0.41 M and 1,196; Halo 3 `040_voi` 2.7 M and 1,719 with 60,946 decorators;
  ODST `h100` 2.8 M and 3,934 with 41,337; Reach `m50` 7.4 M and 1,106 with
  72,268; Halo 4 `m60_rescue` 5.9 M plus 14.6 M from prefabs, 1,031 and
  68,437. Level tags run from 111 MB (CE) to 2.45 GB (Halo 4) on disk; a
  level reaches 200–800 shaders and 240–1,250 bitmaps. From Halo 3 on,
  instanced geometry is 93–100% of the triangles. Halo 4: 400 of 454
  scenarios are children and 2,676 of 2,954 BSPs are prefabs. Halo 2 to
  Reach hold placements inline and again in `scenario_*_resource` tags, and
  the copies disagree; which the game reads is a round 2 question. Kit BSPs
  from Halo 3 on hold import-time data only: decorator sets, runtime decals
  and preplaced decals are empty in all of them.
- 2026-12-09: `1-h4-level.md` in. Halo 4 lays an albedo and normal G-buffer,
  then re-draws each opaque part with a lighting entry into one
  `R11G11B10_FLOAT` target; opaque geometry is fogged by a screen pass;
  exposure is `0.66943 × 2^stops`. Prefab BSPs (2,676 of 2,954) are merged
  into the level BSP at load, and loose level BSPs do not contain them: §10.3
  specifies the merge, and a simulation of it matched all 186,198 lightmap
  instance records over 217 BSPs. Child scenarios (400 of 454) are appended
  to the root in pre-order with block indices remapped (§10.5). The drawn
  geometry is the lightmap tag's; entries are chosen per instance from the
  lightmap's record; the sun is a baked scalar, so a still level needs no
  shadow cascades. MCC does not draw SSAO, cloud shadows, rain, planar fog or
  wetness (by a scan of call sites; an indirect shader index would be
  missed). The definitions JSON has `Lbsp` +296…+315 in the wrong field
  order (§3.1). `halo4_tag_test` was saved with 123 functions named; the
  save also kept about eight functions the bridge's decompile retry
  re-created.
- 2026-12-09: round 2 started for every game as its round 1 closed, and
  `3-h2a-delta.md` (Halo 2 Anniversary against Halo 4, binary and
  definitions only: no tags on disk).
- 2026-12-09: `2-h2-placed.md` in. In Halo 2 the `scenario_*_resource` tags
  are authoritative: `scenario_postprocess` runs on every scenario load in
  the game and in Sapien, clears each block a referenced resource owns and
  replaces it; inline blocks count only where the reference is NONE.
  Placements are created at map load unless flagged otherwise, with unnamed
  scenery, light fixtures and sound scenery created as their BSP activates.
  BSP environment objects become ordinary placements. An object's light is
  a ray under it into the lightmap (texel, incident vector, surface
  diffuse), mapped through the `chocolate_mountain` global-lighting tag;
  scenery with a `scenery object info` entry draws per-vertex lit.
  Decorators draw from `scenario.decorators[0]` within 40 world units.
  Runtime decals are rebuilt from `scenario.decals` at BSP load. Scenario
  light volumes become dynamic lights. Only squads flagged `0x1000` spawn at
  start. `halo2_tag_test` holds 80 more names; the MCC Sapien database was
  read and closed unchanged.
- 2026-12-09: `2-odst-placed.md` in. ODST's scenario load also treats the
  resource tags as authoritative (inline blocks whose resource reference is
  set are cleared and refilled, indices remapped), and each BSP activation
  turns the BSP's environment objects into scenario placements. The hub is
  script-placed: 7 of `h100`'s 1,618 scenery are created automatically.
  Differences from Halo 3: 15 object types, devices take variant and change
  colours from the placement, a placement bit keeps an object out of VISR
  classes, sideways lighting rays scale by radius, faded objects use the
  `stipple` pre-pass, crates cast shadows under the high-quality-shadows
  flag, decorators fade by resolution. Closed from round 1: no lightmap
  array slice is bound per draw, and the per-vertex stream is 5 × RGBA8
  signed RGBE, stride 20. Inline `lightmap BSP's` data in a
  `scenario_lightmap` is read by nothing found in the game build. **The
  `atlas_tag_test` IDA instance crashed** during a batch decompile at 14:31;
  nothing was saved (the `.i64` is as round 1 left it at 13:55), the
  functions found are tabled in the report's §15, and the crash left
  `atlas_tag_test.exe.id0/.id1/.id2/.nam/.til` beside the database; the
  owner had them deleted, and the `.i64` is intact.
- 2026-12-09: `03-graphics-backend.md` in, with two tests on the dumped
  corpus. After a mechanical rewrite (version 450, locations, one std140
  block, `bool` to `uint`, texture and sampler split, `gl_VertexIndex`,
  `out` arguments through a local) 2,441 of 2,464 stages pass naga 30's GLSL
  front end, validator and its WGSL, Metal, HLSL and SPIR-V writers, and on
  this Mac 1,151 of 1,196 passes became real wgpu render pipelines on Metal.
  The 45 refused: 23 with a function that can end without `return`, 15
  `static_per_pixel` passes on an emitter naming gap (`TEXCOORDn_centroid`),
  7 over Metal's 16 samplers a stage. wgpu has no tessellation or geometry
  stage, only boolean occlusion queries, no buffer textures; a cold compile
  of the 1,151 pipelines took 149 s on one thread (0.82 s in a later
  process). Apple's OpenGL 4.1 has no BC6H/BC7 upload, clip control,
  multi-draw indirect, base instance, compute or storage buffers, and 16
  texture units a stage. 99 files and 34,338 lines call glow directly. One
  backend per eframe app. Nothing was drawn, nothing was run on Windows or
  Linux, and Halo CE and Halo 2 shaders were not in the corpus.
- 2026-12-09: `2-ce-placed.md` in. Halo CE places units, items and devices
  at load, then scenery and light fixtures for the current BSP; only
  `not placed` bit 0 is tested. The MCC tag build merges child scenarios at
  load (10 campaign scenarios use them) and rebuilds the BSP switch trigger
  volumes from volumes named `bsp<src>,<dst>` (correcting round 1). An
  object's light is a ray 10 units down from its bounding sphere into the
  lightmap texel, a low mip of the base map, the normal and the incident
  radiosity; with no hit it takes the BSP's defaults, else the global
  default, which is the preview's present stand-in. The sky's ambient
  radiosity and light colours are read only by the lightmapper. MCC forces
  the highest level of detail on every model but one. Detail objects are
  decoded in full. The game reads only the BSP's `runtime decals`, never the
  scenario's `decals`, and in 43 of 55 BSPs their cluster ranges are zero in
  loose tags with no rebuild found: the preview should build from the
  scenario's. Level lens flares share the objects' queue and draw. Only
  encounters not flagged `not initially created` spawn. `haloce_mcc_tag_test`
  holds 78 more names.
- 2026-12-09: the owner: "if wgpu will absolutely work then we can plan to
  switch to that." A proof round (`3-wgpu-proof.md`) follows: every GLSL
  source the preview compiles, Halo CE's and Halo 2's included, through naga,
  and the same passes drawn by OpenGL and by wgpu compared pixel for pixel.
- 2026-12-09: `2-reach-placed.md` in (1,033 lines). In Reach too the
  resource tags win: the game and tool purge the scenario's inline blocks
  and reload them from the `scenario_*_resource` tags. A campaign level
  holds no AI at load (no `m35` squad is `initially placed`). BSP
  environment objects all match a scenario placement by unique id and must
  not be created twice. The stored `can attach to bsp flags` is 0 on most
  mobile placements and has to be computed from the loaded BSPs. 159 of
  389 `20_sword_slayer` placements hide unless a game mode asks for them.
  Stored light probes match objects by id. Decorator placements' stored BSP
  and cluster indices are stale; `m35` has 136,310 placements in 8 sets. The
  BSP's runtime decorator, decal, cubemap and cheap-light blocks are zero in
  loose tags. Open: `fast_checksum_3`, the only link from a scenario cubemap
  to its bitmap image; whether bake-only lights with a lens flare show it;
  the run-time rebuild of the BSP attachment flags. 38 functions named in
  `reach_tag_test`.
- 2026-12-09: round 3 started on the free databases: `3-ce-carryover.md`,
  `3-reach-carryover.md`, `3-h2-carryover.md` (with an independent re-decode
  of Halo 2's nine blob-only fog shaders) and `3-wgpu-proof.md`. For the
  last, the model preview suite was run with every kit set and
  `BABOON_SHADER_DUMP` on (1,296 passed): 367 distinct GLSL sources, all the
  preview compiles.
- 2026-12-09: `2-h3-placed.md` in (121 KB). In Halo 3 the tools rebuild the
  runtime data and the game does not: `tool.exe` and Sapien merge the
  resource tags over the inline blocks (the resource wins), then at BSP load
  bake cluster palettes, decorators, cubemap lists, runtime decals and each
  placement's BSP attachment; `halo3.dll` has none of those builders and
  never reads a resource tag. BSP environment objects are import data only:
  they pair with the scenario's `source = structure` placements. Placement
  flags are stored in a 12-option layout while the binaries test 9 bits, so
  read them by name. Only scenario placements stand on a multiplayer map.
  Objects take a 9-term SH probe plus a dominant light from a fixed order of
  sources ending in the sky model's probe, read from each lightmap BSP tag;
  they never use the per-pixel or per-vertex entries. Shadows are a
  per-caster orthographic map applied as a screen-space box. The decorator
  bake, its 10-ray light gather and RGBE encoding are specified, with eight
  mismatches against Baboon's present packing listed. Renames saved:
  about 155 in `halo3.dll`, 45 in `tool.exe`, 19 in `halo3_sapien.exe`.
- 2026-12-09: per-game digests started (`4-<game>-digest.md`): each folds
  its game's reports into what to load, the frame, the shader generation
  work, the load-time builders to port and the risks.
- 2026-12-09: `2-h4-placed.md` in (128 KB), which completes round 2. A Halo
  4 object caches one 268-byte lighting sample, taken once while it is
  still: the placement's named air probe, nearby air probes, a ray to a
  lightmapped surface with a CPU read of the lightmap, then air probes
  again. Air probes are in the lightmap BSP tag; the six nearest are blended
  by 1/d³. The sample fills exactly the constants the preview already sets.
  Objects stay on `static_probe`, bar 147 render models with their own
  lightmap data and Forge pieces lit by a runtime baker. Scenery casts no
  shadow by default. The sky draws through the ordinary object loop.
  Reflections are always the material's own `reflection_map`. Two rebuilds
  round 1 missed: `structure_meta` is merged into the scenario at load
  (doors, marker effects, flares, light cones, air probes), and scenario
  cluster data is matched to clusters by nearest centroid when stale (260 of
  280 kit BSP rows), correcting round 1 §11. Multiplayer palette objects
  come through the default map variant; shipped Forge maps are variant files
  the kit lacks. Decorators are rebuilt at every BSP connect with light from
  ten lightmap rays. Only `Dynamic` `stli` light instances exist at runtime,
  about 4%. SSAO and cloud shadows are confirmed not drawn in either build.
  The MCC surface sampler does not decompile: its rule is from the 360
  build. `halo4_tag_test` holds about 220 more names.
- 2026-12-09: `3-h2a-delta.md` in. Halo 2 Anniversary multiplayer against
  Halo 4, by comparing the two executables function for function from
  `c_player_view::render` down (10,567 of 12,000 pairs identical) and the
  definitions; no tags on disk. The same: frame order, entry-point selection
  from the lightmap record, lightmap constants, prefab and child-scenario
  merges, exposure and camera effects, fog, sky, decals, explicit shaders
  0–239, entry points 0–39, vertex types, level tag layouts. Different: this
  build draws no decorators (only an editor overlay behind a flag nothing
  sets); water has no ripple stage and a new underwater full-screen pass
  (explicit 58) fed by `structure_design`; 93 of 369 `material_shader` tags
  are its own (64 `srf_pbr*`) and 181 of Halo 4's are absent; lightmap and
  G-buffer texture slots sit six lower; placement elements grow 4 bytes.
  Shader source, `rasterizer_globals` and everything about real levels need
  tags. `halo2a_tag_test` was saved with 142 functions named; its first IDA
  session crashed on the agent's own script before any change, and the agent
  moved the crash's unpacked files out of `~/Halo/halo2amp_mcc/` into its
  scratch folder so the database would reopen.
- 2026-12-09: `4-ce-digest.md` in (round 3 items marked pending). It notes
  that the preview already draws `shader_transparent_generic` on objects
  (`ce/shaders/transparent.rs`) and already loads `.model` references as
  `.gbxmodel`; only the structure path is missing for both. Its risks: no
  Halo CE shader has been through naga or wgpu, equal-depth multipass across
  separate pipelines is untested, and whether blam-tags has a Halo CE
  collision-BSP ray test and leaf lookup is not in the reports.
- 2026-12-09: checked the engine for that. blam-tags has the Halo 3-family
  collision BSP's packed encodings (`collision_codec.rs`), a point-to-leaf
  descent on a tree it has just imported (`collision_import.rs` `leaf_at`)
  and a ray-against-surface test inside its verifier
  (`collision_verify.rs` `ray_polygon`), but no public query on a tag read
  from disk (ray to surface, point to leaf and cluster) for any game, and
  nothing for the Halo CE or Halo 2 collision BSP layouts. Every game's
  object lighting, and CE's camera-cluster lookup, need that query.
- 2026-12-09: `4-reach-digest.md` in (round 3 items marked pending). Its
  risks: bodies read on the 360 build only, the unchecked lightmap byte
  order, `fast_checksum_3` unread, and under wgpu the per-vertex light-probe
  buffer needing a storage buffer or integer texture indexed by vertex.
- 2026-12-09: `4-h3-odst-digest.md` in, with a table (§10) of 13
  contradictions between the Halo 3 and ODST reports. About 13 load-time
  builders must be ported for Halo 3, five of which need a BSP leaf query
  and a collision ray. A caution on ODST: its reports compared against
  Ares, not against `halo3.dll`, so several differences listed as ODST's
  (the per-vertex path for clusters among them) hold in Halo 3 MCC too;
  ODST's tool database was never opened and its game database crashed, so
  environment objects, the decal bake offset, decorator light and the 17
  inline lightmaps stay unresolved for ODST.
- 2026-12-09: `4-h2-digest.md` in (round 3 items marked pending).
  Structure, objects and decorators share one state-sorted primitive list
  per render layer (25 layers in MCC's order); lightmap-layer
  implementations 0 and 1 are new, 2 and 3 exist for objects. One per-frame
  gather over the clusters near the camera decides fog, sky on or off, clear
  colour, far clip and the bloom and gamma overrides. Lightmap pages are
  uncompressed (236 MB on `07a`, 107 MB in one BSP). One contradiction is
  open: whether structure parts draw as lists or strips
  (`01-engine-inventory.md` §A5 against `1-h2-level.md` §2.2).
- 2026-12-09: `4-h4-digest.md` in, with the Halo 2 Anniversary notes folded
  in and a list of round 1 claims round 2 corrected. A Halo 4 level is
  assembled at load, not stored: child scenarios, prefab BSPs,
  `structure_meta` and the cluster-data match; only the prefab merge is
  verified on data. Zone sets bound the scale: at most 3 of `m60_rescue`'s
  27 BSPs (3.1 M triangles) against 2.45 GB of tags for the whole level. Its
  risks: the MCC surface sampler does not decompile (its rule is from about
  40% of the 360 body) and object surface lighting and all decorator
  lighting depend on it; un-lightmapped structure selects an entry no shader
  compiles (20 level lightmap tags and two missions), so the preview needs a
  chosen deviation there; the order of the `structure_meta` and child
  merges is unread in MCC.
- 2026-12-09: `3-h2-carryover.md` in. The independent re-decode of Halo 2's
  fog shaders agrees with round 1: the blobs are byte-identical, shaders 0
  and 8 match term for term (they are DXBC `ps_5_0`), and 1–7 are now
  written out for the first time; the gradient is a 16-entry cosine table,
  and shaders 2, 4 and 5 are never selected. MCC's bloom chain, gamma and
  decal pixel shaders are embedded blobs with no kit source too; all are
  decoded. Closed: planar fog (plane choice, constants), patchy fog (draw
  and animation), bloom and gamma defaults (constants), a negative sky
  `movement scale` (used as written), object lighting with no lightmap (the
  state is zeroed: black lights, ambient 0.0336), object shadows (a blurred
  silhouette, not a depth map), the bucket "loaded" test (constant true,
  with a load-time build of `cache data` from raw vertices), decal
  placement and blends, water, and the resource merge in tool and the
  lightmapper (the same path as the game; a Sapien save does not strip
  inline blocks). Detail objects are not drawn in MCC. 50 more names in
  `halo2_tag_test`.
- 2026-12-09: `3-reach-carryover.md` in. `fast_checksum_3` is Jenkins
  lookup3's final mix over `int(pos·10)`; it reproduces the stored values
  (25 of 25 on `forge_halo`, 111 of 121 on `m35`, whose other 10 cubemaps
  have no image). The BSP attachment rebuild is read in full. The `stli`
  postprocess sets `has lens flare` at every load. MCC re-reads match the
  360 build but for: the single-pass-only mode is constant false; water is
  one instanced 225-triangle patch per water triangle through four "flat"
  entries, with no tessellation; part flags are rebuilt at BSP connect. The
  accumulation target is `R11G11B10F`; auto exposure reads luma from the
  bloom buffer's alpha. The lightmap decode is checked against data with a
  failing control for each check: pixel data is little-endian whatever the
  `xbox360 byte order` flag says, Baboon's bitmap decode matches an
  independent decoder on 20,000 of 20,000 texels, directions come out unit
  length and the lightmap UV is vertex-buffer slot 1. Model flag bit
  positions differ between kit tags' embedded layouts: resolve by option
  name. 49 more names in `reach_tag_test`.
- 2026-12-09: `3-ce-carryover.md` in (2,917 lines; the front part is the
  index, short answers, corrections to rounds 1 and 2 and the open list;
  sections A–F came from five parallel researchers). Placed decals: the
  game rebuilds `runtime decals` and their cluster ranges from the
  scenario's `decals` at every BSP load (code round 2 missed because the
  database does not hold it as a function); tool runs the same code; the
  loose block is stale, so build from the scenario's; the rule, the seed's
  float sequence and the decal geometry are transcribed. Fog screen: full
  maths, with a one-pass depth-buffer equivalent. There is no fog colour or
  fixed-function fog: transparents fade by blend function, objects take
  atmospheric fog once per object and planar fog per vertex. Water: up to
  three passes, the ripple target rebuilt once a frame. Glass and
  `shader_transparent_generic` (a pixel shader compiled per shader from
  `transparent_generic_shader.psh`) are specified. Weather draws in the
  sorted transparent pass. MCC zeroes the specular lightmap's constants
  before upload, so that pass adds nothing. Difficulty bits have no reader.
  The Euler convention is transcribed. Level-of-detail cutoffs are reversed
  at load. Mirrors are drawn by default. Open: the dead-unit pose (330 of
  542 kit biped placements are `dead`), decal depth bias under D3D11, and
  nothing was compared with a running game. `haloce_mcc_tag_test` now holds
  409 names. Closing HCEX, tool and Sapien without saving still rewrote
  their `.i64` files (HCEX grew by about 16 KB).
- 2026-12-09: the wgpu proof gained an equal-depth multipass test (one pass
  writes depth, later passes with other shaders draw at EQUAL), which Halo
  CE's structure, Halo 2's layers and the gen3 albedo-then-lit passes all
  rely on.
- 2026-12-09: the Halo CE, Halo 2 and Reach digests now hold round 3; no
  item in them is marked pending. Still open in them: Halo CE's dead-unit
  pose and a collision ray test in the engine; Halo 2's lists-or-strips
  question, the resource-merge table and the object-on-object light branch;
  Reach's one-or-two lighting paths and the bodies still read only in the
  Xbox 360 build (decals, the lightmap ray sampler, shadows).
- 2026-12-09: `3-wgpu-proof.md` in. Run on one machine (Apple M5, Metal,
  wgpu and naga 30.0.0); nothing ran on Windows or Linux. Proven on Metal:
  every real shader source becomes a pipeline after a mechanical rewrite
  (365 of 365 dumped sources, 59 of 59 Halo CE and Halo 2 pairs, 1,196 of
  1,196 gen3 pairs and 72 depth-only); flare occlusion as a fraction by a
  resolve pass; buffer textures as a storage buffer or `R32Uint` texture;
  reversed depth; BC1 to BC7 uploads; 200,000 instances in 1.7 to 4.0 ms;
  equal-depth multipass, on condition that every vertex stage declares
  `invariant gl_Position` (without it 12 to 49% of pixels are holes);
  eframe 0.37 on its wgpu backend; windowless tests with bit-identical
  read-backs. Failed as stated: pixel identity with OpenGL (86 to 96% of
  gen3 pairs within 1e-3, the rest isolated pixels; Halo CE and Halo 2
  identical coverage with 1 to 41 flipped pixels), so reference pictures
  are re-made per backend. Measured: 124 ms a cold pipeline, blocking, 3.5
  times faster on eight threads, 0.7 to 3 s for 2,392 pipelines in a later
  process; about 45,000 draws in 8 ms of one thread. Found: naga's MSL
  writer mis-lays std140 arrays of scalars and 2-vectors, silently; naga
  truncates an array layer where OpenGL rounds; three emitter faults
  (`_centroid` in varying names, an unassigned input in 138 Halo 4 stages,
  functions that can fall off their end); 16 samplers a stage on Metal.
  Unproven: everything at run time on Windows and Linux (FXC, Direct3D 12,
  Vulkan and GL drivers, pictures), sampler-state grouping on real
  materials, a real level's pipeline count, Baboon's own patched pairs,
  the pass-state to pipeline-key port, eframe-wgpu under several
  viewports. Offline only: SPIR-V valid for 2,954 of 2,954 modules; DXC
  (its macOS build) compiles naga's HLSL for 2,954 of 2,954 stages. A check
  crate for Windows and Linux runners is prepared and has run only here
  (628 of 628 on Metal).
- 2026-12-09: the plan's section 1 carries that verdict; its verification,
  risks and decisions were adjusted to it. Research is complete; the plan
  waits on the decisions at its end.
- 2026-12-09: the scripts the reports cite were copied out of the session's
  scratch folder (which a reboot clears) to `todo/scenario-preview/` in
  this checkout, listed in `.git/info/exclude` so it stays local: the wgpu
  proof's harnesses, rewrite script, result files and the check crate with
  its shader sets (`wgpu-proof/`), the corpus dump driver (`corpus/`), the
  Halo CE decal and survey scripts (`ce/`), the Halo 2 layout and
  disassembly scripts (`h2/`), the Reach lightmap decode and checksum
  scripts (`reach/`) and the Halo 4 prefab merge simulator
  (`h4-prefab-merge/`). Not copied: translated shader corpora, pictures,
  decompiler output and build output, all of which can be made again.
- 2026-12-09: the owner answered the plan's decisions (recorded in the
  plan's last section): wgpu yes; build beside the current preview; the
  engine's `object-simulator` branch to be looked at together before
  deciding where level logic lives; Halo 3 first; the default view and the
  choice of BSPs match Sapien; portal visibility ported for every game;
  reference captures set aside; full feature sets, nothing left out; local
  branches. On Halo 2's shaders without source the owner asked how the
  preview draws Halo 2 bloom today: `h2/bloom.rs` and
  `h2/shaders/bloom.frag` are hand-written from a reading of the engine.
  Against the blobs' decode (3-h2 §3.2) the threshold and composite steps
  agree; the middle does not (the game: fixed 480, 240 and 120-row targets
  and four 4-tap passes whose spread grows 1.25 times a pass and whose
  alpha gains 1.4 a pass; the preview: one quarter-size target and two
  rounds of a separable 9-tap blur with no gain, so by this reading the
  self-illumination glow is about 3.8 times weaker than the game's). That
  is a comparison of code with the report, not of pictures.
- 2026-12-09: `object-simulator` against the engine's `master`: 14 commits
  on a base of 2026-11-28 (`2c2e5d4`); `master` is 673 commits past it (445
  files); the branch adds five crates and changes `Cargo.toml`,
  `blam-tags/src/api.rs` and the definitions pointer (`558b6af`, a commit
  that exists only in the local submodule); `git merge-tree` reports no
  textual conflict. Not tested: whether the branch's crates compile against
  today's engine.
- 2026-12-09: round 4 (visibility, Sapien's view, features brought back in
  by the full-feature-set decision; one agent per game, reports to be
  `5-<game>-visibility-sapien.md`) was started and stopped within minutes
  at the owner's word, to be picked up next session. No database was
  opened and no report written. The six briefs are kept in
  `todo/scenario-preview/round4-briefs/`.
- 2026-12-09 (second session): round 4 relaunched from the saved briefs
  (scratch moved to the new session's scratchpad) and finished; six reports
  `5-<game>-visibility-sapien.md` (ce, h2, h3, odst, reach, h4 — the last
  covers H2A too). Common result: every game draws by a per-frame portal
  walk from the camera's cluster; the stored PVS gates drawing only in CE
  (as a pre-test) and debug modes elsewhere, and drives activation, effects
  and audio. A camera that has never been inside a cluster draws nothing
  (CE, H2) or starts from a clamped first cluster (H3, ODST, Reach, H4).
  Sapien: CE and H2 open BSP 0 one at a time; H3/ODST/Reach/H4 open zone set
  0; scripts off by default everywhere. Data to rebuild: H3 stale PVS on
  Guardian and `s3d_edge` (repair rule in the H3 report); H4 stale
  instance groups (Guardian covers 635 of 890 instances). Reach and H4
  Sapien answers rest on shared editor code only (no usable Sapien
  binary). Corrections to earlier rounds: H4 rain occlusion does run in
  MCC; ODST applies the +0.1 decal offset. Not reached: CE weather and
  decal bias, Reach flocks/rain/mvar, H2 weather particle draw and screen
  effects. Incidents: H2's agent drove IDA's GUI (Cmd-Q via System
  Events) and took one screenshot when the bridge could not reach a
  database (no damage; a `.$$$` save temporary is left in
  `~/Halo/halo2_mcc`); an older stray unpacked ODST Sapien-play database
  was deleted at the owner's word.
- 2026-12-09 (second session): the engine's `object-simulator` branch was
  merged onto today's `master` in a detached worktree
  (`~/Source/blam-tags-objsim`, uncommitted) and passes build, clippy,
  its own tests and the engine suite (two held failures only). The owner
  then decided decision 3: level logic lives in the blam-tags workspace
  where relevant (recorded in the plan).
- 2026-12-09 (second session): decision 11 study, `6-h2-dxbc-runtime.md`.
  Halo 2 MCC's 51 unique DXBC `ps_5_0` blobs convert at runtime: a native
  Rust DXBC → WGSL → naga translator (prototype about 1,080 lines,
  production estimate 2,000–2,500, no new dependencies; 25 opcodes used).
  All 51 make Metal pipelines; against an independent DXBC interpreter
  192 of 196 runs agree (the four exceptions explained), and against round
  3's engine formulas all 56 runs agree. Blobs read from the user's own
  binaries (same 51 in tag_test, Sapien, both tools and Guerilla),
  identified by container hash. About 26 matter for a level preview.
  Today's `bloom.frag` differs from the game's in threshold taps, blur and
  alpha. Prototype and proof in `todo/scenario-preview/h2-dxbc/`.
- 2026-12-09 (second session): the wgpu check ran on Windows and Linux for
  the first time (private repo `baboon-ci-test`, run 48427286136). DX12 with
  DXC on WARP 628/628; Vulkan on lavapipe 628/628; Metal (hosted macOS)
  628/628; DX12 with FXC 624/628 (four FXC internal compiler errors,
  "argument pulled into unrelated predicate" / "unread predicate", on two H2
  `.psh` passes and two gen3 passes); GL on llvmpipe 619/628 (seven over
  16 sampled textures, two naga panics at index 16). Software adapters only:
  no vendor driver was exercised.
- 2026-12-09 (second session): the 51 Halo 2 shaders translated from DXBC
  joined the wgpu check (679 sets); FXC made non-gating. Run 48430690283,
  green: every backend, GL and FXC included, makes all 51 translated Halo 2
  shaders. Totals: DX12+DXC 679/679, Vulkan 679/679, Metal 679/679,
  DX12+FXC 675/679 (the four FXC predicate errors), GL 670/679 (the nine
  limit cases).
- 2026-12-09 (second session): Phase 0 measurements, `7-phase0-measurements.md`.
  One zone set per game loads in 0.03–1.70 s single-threaded; peak RSS with
  every tag held 0.2–4.8 GiB (Reach m50 largest), under 0.93 GiB when each
  tag is decoded and dropped. Core pipelines per level: H3 645, ODST 781,
  Reach 784, H4 223, H2 76–138, CE 91–281 (23–28 s cold on 8 threads for
  gen3; 44–53 s with shadow and dynamic-light entries). Samplers: H3 has 10
  and ODST 27 materials needing 17–18 states, over Metal's 16; texture
  counts per material reach 22–29 (upper bounds).
