# Scenario preview

Status: **proposal, decisions taken 2026-12-09** (the last section records
them). Nothing built. A fourth research round is planned and not yet run:
visibility, what Sapien shows, and the features an earlier draft left out. The research behind it is in
`docs/scenario-preview-research/`: `README.md` is its index and log, the
`4-<game>-digest.md` files are the per-game summaries this plan is drawn from,
and each digest points into the full reports.

The aim: a `.scenario` opened in the Model Preview draws the level as its game
draws it. That means the structure with its lightmaps, the sky and atmosphere,
every placed object with its own shaders, lighting and attachments, decorators,
decals, water, lights and effects, for Halo CE, Halo 2, Halo 3, ODST, Reach and
Halo 4 (and Halo 2 Anniversary multiplayer when its tags are on disk).

## The short version

- **A level is a different kind of thing from what the preview draws today.**
  The preview is one merged mesh with one skeleton, no per-draw transform and
  one lighting constant per frame. A level is thousands of instances of
  hundreds of meshes, each lit by its own lightmap record, with thousands of
  objects each lit by a sample of that lightmap. This is a new renderer and a
  new data model, not an extension.
- **Most of the work is not drawing.** Loose kit tags hold import-time data.
  The games (or their tools) assemble a level at load: merging resource tags,
  child scenarios and prefabs, choosing the lightmap tag's copy of the
  geometry, rebuilding cluster palettes, decals, decorators and BSP
  membership, and sampling the lightmap for every object. About a dozen such
  builders per game family have to be ported, and they need a collision query
  the engine does not have.
- **The shader translators carry over.** The lightmapped entries already
  translate; the gaps are the world and rigid vertex types, feeding the new
  inputs, and the Halo CE and Halo 2 structure passes.
- **Proposed: rebuild the preview's renderer on wgpu around a scene of
  drawables, put the level logic in the engine, and bring the games across one
  family at a time, Halo 3 first.** The current OpenGL preview stays shippable
  until the new one matches it, and is the pixel oracle for the port.

## What the research found

### What every game does

| | Halo CE | Halo 2 | Halo 3 / ODST | Reach | Halo 4 |
| --- | --- | --- | --- | --- | --- |
| BSPs drawn at once | One | One | A zone set (ODST hub: 3 of 11) | A zone set | A zone set (3 of 27 on `m60_rescue`) |
| Geometry drawn | The BSP's own | The lightmap tag's copy | The lightmap tag's copy | The lightmap tag's copy | The lightmap tag's copy, prefabs merged in |
| Lightmap | r5g6b5 pages + incident radiosity per vertex | True-colour pages + incident direction; per-vertex buckets | One BC3 array a BSP (SH) + per-vertex + probes | Two textures a BSP (dual vMF) + per-vertex + probes | BC3/BC5 arrays (vMF) + per-vertex + probes; sun baked |
| Structure shading | Fixed multipass at equal depth | Shader-template layers; lightmap layer's implementation = lightmap mode | Albedo, then a lit entry chosen per part | Same, with a single-pass twin | G-buffer, then a lit entry chosen per instance |
| Sky | Model scaled 1/1024 about the camera, drawn first | Model at camera × movement scale, after opaques | A scenery object at true size | A scenery object | A scenery object |
| Fog on opaque | A pass over structure; constants in every other shader | Full-screen pass over a depth target | Per vertex in every lit shader | Full-screen pass through a table | Full-screen pass through a table |
| Object light | A ray down into the lightmap | A ray into the lightmap, mapped through `chocolate_mountain` | SH probe: stored probes, else a ray and a texel | Stored probes, else rays, else air probes | One cached sample: air probes, else a ray and a texel |
| Placements read from | The scenario, children merged | Resource tags over inline blocks | Resource tags over inline blocks | Resource tags over inline blocks | Root + children + `structure_meta`, merged |
| Decorators | Detail objects baked in the BSP | Scenario cells, light baked | Rebuilt from scenario placements, 10-ray light | Same | Same, at every BSP connect |
| Camera effects | None | Bloom and gamma from the fog gather | Exposure, bloom, tone curve | Exposure, bloom, colour matrix | Exposure, bloom, filmic curve, grading |

Full tables: section 1 of each digest.

### What loose tags lack

The game does not draw what the kit's tags hold as stored. Per game family the
preview has to do at load what the game, or for Halo 3 its tools, does:

- **Merges.** Resource tags replace inline placement blocks (Halo 2, Halo 3,
  ODST, Reach). Child scenarios append to the root (Halo CE, Halo 4).
  `structure_meta` and prefab BSPs merge into Halo 4's scenario and BSPs.
- **Geometry.** No tag from Halo 3 on holds a vertex or index buffer: all are
  built from raw vertices, choosing the lightmap tag's copy when its checksum
  matches.
- **Cluster palettes.** Atmosphere, camera-effect and weather indices per
  cluster come from the scenario, by index or by nearest centroid when stale.
- **Runtime decals, decorator blocks and their baked light, cubemap lists,
  BSP membership of placements.** Empty in every kit BSP from Halo 3 on.
- **Tag postprocess.** Atmosphere and camera-effect tags store raw values the
  tools compile.
- **Object lighting.** Every game samples the lightmap on the CPU through a
  collision ray.

Sections 5 of the digests list each builder with where its rule was read.

### Scale

| | CE `a10` | H2 `07a` | H3 `040_voi` | ODST `h100` | Reach `m50` | H4 `m60_rescue` |
| --- | --- | --- | --- | --- | --- | --- |
| Triangles, every BSP | 0.36 M | 0.41 M | 2.7 M | 2.8 M | 7.4 M | 20.5 M |
| Largest set drawn together | 0.06 M | 0.13 M | 2.7 M | 3 BSPs | 7.4 M | 3.1 M |
| Structure parts | 566 materials | 589 slots | 15,408 | 35,836 | 46,532 | 28,004 |
| Object placements | 788 | 1,196 | 1,719 | 3,934 | 1,106 | 1,031 |
| Decorators | up to 108,624 | 5,020 | 60,946 | 95,819 | 72,268 | 68,437 |
| Shaders / bitmaps | 204 / 237 | 358 / 542 | 571 / 1,122 | 760 / 1,243 | 719 / 1,114 | 785 / 1,080 |
| Level tags on disk | 111 MB | 479 MB | 513 MB | 1.07 GB | 901 MB | 2.45 GB |

From Halo 3 on, instanced geometry is 87–100% of the triangles. The engine
parses level tags at 200–600 MB/s but peaks at 7–14 times a tag's size in
memory, so tags are decoded and dropped one at a time.

### Where Baboon stands

`00-baboon-current-state.md` has the detail. In short: a scenario merges the
ticked BSPs' render geometry into one mesh and reads nothing else of the
level. Halo CE and Halo 2 BSPs arrive through JMS and ASS with no UVs or
shaders. Textures are decoded to 8-bit RGBA on the CPU with a 1,024 cap.
Nothing is culled. The camera only orbits. 99 files call OpenGL directly.
What does carry over: the shader translators, each game's material
resolution, the pass orders and constants of each game's object pipeline, the
effect, particle, cloth and antenna simulations, decorator instance packing
(with eight corrections for Halo 3), and the test harness's shape.

## Proposal

### 1. The renderer moves to wgpu

The proof round (`3-wgpu-proof.md`) tested the move item by item, on one
machine: an Apple M5 on Metal, with wgpu and naga 30.0.0, the versions
Baboon's lock file already holds. **Nothing ran on Windows or Linux.**

**Proven on Metal**

- **Every shader the preview compiles today becomes a wgpu pipeline** after
  a mechanical rewrite: 365 of 365 sources from the preview's own test run,
  all 59 Halo CE and Halo 2 pixel passes, and all 1,196 Halo 3, ODST, Reach
  and Halo 4 pass pairs with 72 depth-only passes. Nothing was found that
  cannot be expressed.
- **The translation means the same.** Drawn both ways with the same inputs,
  every structural difference from the OpenGL picture has a known cause and
  a fix.
- **Each thing OpenGL gave that wgpu lacks has a replacement that was
  built and measured:** flare occlusion as a fraction (a resolve pass, exact,
  same frame), buffer textures (a storage buffer or an `R32Uint` texture, 0
  of 131,072 values differ), and equal-depth multipass across pipelines
  (holds once every vertex stage declares `invariant gl_Position`).
- **What a level needs and Apple's OpenGL 4.1 cannot do, works:** BC1 to BC7
  uploads with no CPU decode, including arrays, cubes and mips; reversed
  depth (at a distance of 10,000 units it resolves 0.002, where a standard
  depth buffer resolves no better than 1,024); 200,000 instances in one
  draw in 1.7 to 4.0 ms; more than 16 textures a stage. Forty passes of the
  translated corpus that do not link in Apple's OpenGL build on wgpu.
- **The app side:** eframe 0.37 on its wgpu backend shows a scene drawn into
  its own HDR and depth targets inside a panel, and a windowless device
  gives bit-identical read-backs for tests.

**Not as hoped**

- **Pictures are not pixel-identical to OpenGL's.** With the fixes, 86 to
  96% of the Halo 3 to Halo 4 pairs agree within 1e-3; the rest differ in
  isolated pixels (float rounding, mip choice at triangle edges). Halo CE
  and Halo 2 have identical coverage and 1 to 41 flipped pixels of about
  14,700. Reference pictures are re-made for the new backend, and the gates
  compare within a tolerance.
- **A cold pipeline costs 124 ms** and the call blocks: 20 to 40 times
  OpenGL's compile. Eight threads give 3.5 times. Later runs are fast
  (0.7 to 3 s for 2,392 pipelines) because the system caches them. A level
  of 700 materials at four passes each is at most 1.6 minutes cold on eight
  threads and seconds after; how far under depends on how many distinct
  shader pairs a level has, which is not yet counted. The preview needs
  worker threads and a loading state.
- **Six changes to how Baboon emits shaders.** Two work around defects in
  naga 30: arrays of scalars in a uniform block are laid out wrongly on
  Metal, silently, and an array-texture layer is truncated where OpenGL
  rounds. Two are faults in the emitters that today's preview never meets
  or that OpenGL hides (a `_centroid` semantic read as part of a name; an
  input left unassigned in 138 Halo 4 stages). One is Metal's limit of 16
  samplers a stage, met by sharing samplers by state. One is `invariant
  gl_Position` on every vertex stage. Section 8 of the proof lists 22
  things a port must handle; none stops it.

**Unproven**

Everything at run time on Windows and Linux, which is where the editing
kits themselves run. Two offline checks passed here: naga's SPIR-V for all
2,954 modules is valid, and DXC compiles naga's HLSL for all 2,954 stages.
Not run anywhere: Direct3D 12 pipeline creation, any Vulkan driver, any
picture, and FXC, the older compiler wgpu falls back to when DXC is not
beside the app (34 stages sample inside loops, a shape FXC is known to
refuse). A check crate that makes pipelines from 628 of these shader sets on
every adapter it finds is prepared for Windows and Linux runners and has run
only on this Mac.

**So the proposal is** to plan on wgpu and make the Windows and Linux check
the first act of Phase 0, before anything is built on it. The app would ship
DXC rather than rely on FXC. Staying on OpenGL was weighed in
`03-graphics-backend.md`: on macOS it stops at 4.1, with no BC6H or BC7, no
reversed depth, no base instance and 16 texture units, and a level needs
those.

### 2. A scene, not a mesh

The preview's data model becomes a scene the renderer walks, in place of one
`RenderModelPreview`:

- **Meshes** are uploaded once per definition. **Instances** carry a
  transform, their lightmap record (per pixel, per vertex, probe or none),
  cubemap, fade and sort data. An instanced-geometry definition drawn 500
  times is one mesh.
- **Objects** are instances of a model with their own skeleton, pose,
  permutation and variant, change colours, function values, lighting sample
  and attachments. The object preview becomes a scene of one object.
- **Per-draw constants** replace the per-frame ones: every stage can read
  values per view, per BSP, per cluster, per instance and per object.
- **Stages** are data: each game's frame is an ordered list of stages with
  their targets, read from the digests' frame tables, that the renderer runs
  over the scene. A stage names which drawables it takes and with which
  shader entry.
- **Visibility as each game computes it**: the camera's cluster, its
  portals and potentially-visible set, then frustum and distance over
  instance and object bounds with the games' own fade distances. This is
  ported for every game (decision 7); round 4 reads it. A free camera can
  also sit where no game camera does, outside every cluster, and what is
  drawn then is one of the things that round settles.
- **Resources** (textures, shader modules, pipelines) live in caches above
  any one preview, with a memory budget and block-compressed upload without
  CPU decode. Pipelines compile on worker threads behind a loading state.
  The system keeps compiled shaders between runs on Metal; wgpu's own
  pipeline cache does nothing there or on Direct3D 12.
- **A free camera** with a level-sized, reversed depth range beside the
  orbit camera.

### 3. Level logic goes in the engine

Everything that is not drawing is engine work, testable against kit tags
with no GPU:

- A **scenario model** per game: placements, palettes, names, zone sets,
  skies, decals, decorators, lights, cluster data, with each game's merges.
- **Structure and lightmap readers** that keep what a level needs: both
  geometry copies and the choice between them, cluster, instance and part
  identity, flags and sort data, lightmap UVs, per-vertex light, probes, and
  the lightmap textures as stored bytes. Native decodes for Halo CE and
  Halo 2, which exist only as JMS and ASS today.
- **Collision queries** for the three collision layouts: a ray to a surface
  and a point to its leaf and cluster. Object lighting, decorator light,
  decals, BSP membership and Halo CE's camera cluster all rest on them.
- **The builders**: cluster palettes, tag postprocess, runtime decals and
  decal meshes, decorator blocks and baked light, cubemap lists, placement
  creation rules, device poses, the object lighting samplers.

The scenario-to-objects half of this is the same ground as the banked object
simulator (`blam-sim` and the generated tag types on the engine's
`object-simulator` branch). The proposal is to build the level logic there,
on those generated types and their binder, with files and names laid out as
Ares has them.

### 4. Shader generation grows

- **Halo 3, ODST, Reach:** compile the `world` and `rigid` vertex types (the
  translator takes them; only `skinned` is compiled today) and the entries a
  level uses: `static_per_pixel`, `static_per_vertex`, `static_sh`,
  `static_prt_*` on structure, the single-pass twins and imposter entry on
  Reach, `stipple` on ODST, water's own entries, the decal method on world
  vertices, and the explicit screen passes (fog, shadow apply, patchy fog).
- **Halo 4:** the `world` and `rigid` passes of the techniques a level uses
  (they translate today), the object-lightmap entries, and the explicit
  shaders for fog, lights with gobo and shadow, and the single-pass
  composite.
- **Halo 2:** lightmap-layer implementations 0 and 1, world and rigid
  classifications of every layer, the sky's vertex shaders, planar fog and
  water passes. The nine atmospheric and patchy fog shaders, with the bloom,
  gamma and decal pixel shaders, exist only as compiled blobs in the
  executable: no source ships. Those would be written by hand from the
  decode, which round 3 derived a second time independently and found to
  agree. This is the one place the plan departs from translating source.
- **Halo CE:** about fifteen structure pass families from the kit's own
  `fx`, `vsh` and `psh` source, and world-space stages for the transparent
  types. Its vertex stages are written by hand per stage today; whether the
  kit's `.vsh` can be translated instead is to be tried first.
- **One back end.** The emitters write shaders the new renderer's bindings
  expect (uniform blocks, explicit locations, separate samplers) in place of
  loose uniforms set by name.

Sections 4 of the digests list every entry with what feeds it.

### 5. The preview

- **The preview matches Sapien** (decisions 5 and 6): which BSPs or zone
  set a scenario opens on, how the others are chosen, and which placements
  exist in a still view are whatever each game's Sapien does. Round 4 reads
  that per game. What is known so far: Sapien creates placements the game
  leaves to scripts (those flagged not to be created automatically), and
  ODST's hub is nearly empty without them.
- Toggles for each layer of the level, and for what Sapien's default leaves
  out, whatever that turns out to be per game.
- Picking a placement, instance or decorator names it and opens its element
  in the scenario's tab.
- Attached things (lights, flares, effects, antennas, cloth, widgets) come
  with each object through the readers the object preview has, under a
  budget and a distance cut.
- The Model Setup cards, the Material Editor and the snapshot carry over.

### 6. Verification

- **The port has an oracle.** The current preview gives a reference picture
  for every object shot, and the new renderer must match it before the old
  one goes. The match is within a tolerance with a count of differing
  pixels, not equal hashes: the proof round showed the two backends differ
  in isolated pixels. The new renderer keeps OpenGL's clip space and
  orientation so that the comparison holds.
- **Levels have none.** Captures from the game are set aside for now
  (decision 8), so a level is checked by its parts: each builder against
  data, each stage against the function it was read from, and the picture
  by eye against Sapien and the game.
- **Builders are checked against data**, as Halo 4's prefab merge was
  (186,198 of 186,198 lightmap records matched).
- Every gate has a case that disagrees.

## Order of work

Each phase ends on something that can be looked at and gated. Steps inside a
game follow section 9 of its digest.

**Phase 0: settle before building.**

1. Run the prepared wgpu check on Windows and Linux: first on hosted
   runners (software Direct3D 12 and Vulkan), then on a Windows machine
   with a GPU, with both DXC and FXC. A refusal there is found before
   anything rests on it.
2. Measure a level load through the engine as it is: time and peak memory
   for one zone set per game. Count one level's distinct shader pairs, to
   turn the per-pipeline compile cost into a level's.
3. Round 4 of the research: visibility, Sapien's view, and the features
   brought back in by decision 9.
4. The look at the `object-simulator` branch (decision 3).

**Phase 1: the foundation, shared by every game.**

1. Engine: the scenario model with each family's merges; structure and
   lightmap readers that keep identity; stored texture bytes; collision
   queries. Checked against every kit level.
2. Renderer: the wgpu toolkit, the scene, stages as data, the caches, the
   free camera, and a headless harness with pixel gates.
3. The shader emitters' new back end.
4. The app running on eframe's wgpu backend behind a build feature, with
   the three OpenGL uses outside the preview moved across.

**Phase 2: Halo 3, end to end.** First its object preview on the new
renderer, matched against the current preview's pictures. Then the level:
structure under the sky's default light; lightmaps (per pixel, per vertex,
probe, PRT); sky and sun; camera effects; atmosphere; placements with BSP
membership, variants and devices at rest; object lighting, then shadows;
cubemaps, lights and flares; water; decals; decorators; structure
transparents, patchy fog, effect scenery, weather and flocks.

**Phase 3: ODST**, as differences from Halo 3: the `stipple` fade, externs
by name, 15 object types, the camera-effects overlay, VISR over a level,
and an answer for its script-placed hub.

**Phase 4: Reach.** Objects across, then the level: the single-pass stage,
dual-vMF lightmaps, the screen fog pass, the shadow mask, cubemaps by
checksum, `stli` lights, decorators with level-of-detail blocks, water as
instanced patches.

**Phase 5: Halo 4.** Objects across, then the level: the three merges, the
G-buffer frame, vMF lightmaps with the baked sun, air probes, Dynamic
lights, light cones, decorators. Halo 2 Anniversary follows when its tags
are on disk.

**Phase 6: Halo 2.** Objects across, then the level: resource merge and
environment objects, the lightmap tag's geometry, the per-layer sorted
list, lightmap modes 0 and 1, the fog gather with sky and clear colour, the
depth target and the hand-written fog passes, object lighting through
`chocolate_mountain`, decorators from the scenario's cells, water, decals,
bloom and gamma.

**Phase 7: Halo CE.** Objects across, then the level: native BSP decode,
the lightmap and diffuse passes, specular and reflection, cluster lookup
with sky and fog, transparent structure in the shared sort, placements,
object lighting, shadows and dynamic lights, flares and detail objects,
decals, weather, fog screen and mirrors.

**The switch.** The shipped app moves to wgpu once every game's object
preview passes its gates there; the OpenGL preview and the egui fork's
context patch are then deleted. *Done 2026-12-12:* the app is wgpu only
(DX12 with static DXC on Windows, Metal, Vulkan; no GL fallback), and the
GL preview, its oracle, the `wgpu-preview` feature, `BABOON_RENDERER` and the
egui fork are gone.

Halo 3 goes first because four games share its path, its evidence is the
best (Ares, the symbolled build, and MCC's game, tool and Sapien all read),
and its tools hold the builders the others' games share. Halo CE is the
alternative first game: the smallest level, nothing cache-only, one BSP at
a time. It would prove the scene, the placements and the lighting sample
sooner, and prove instancing, compressed arrays and the builders later.

## Risks and open questions

**To settle before building**

| Risk | What settles it |
| --- | --- |
| wgpu on Windows and Linux: nothing was run there, and FXC may refuse 34 stages | The check crate from the proof round, on hosted runners and then on a Windows machine with a GPU; ship DXC |
| Cold shader compiles: 124 ms a pipeline on Metal, blocking; a level's pipeline count is unknown | Count one level's distinct shader pairs; worker threads and a loading state |
| Memory: a parsed tag peaks at 7–14 times its size; Halo 4's `m60_rescue` is 2.45 GB of level tags | Measure one zone set; decode and drop; read only the lightmap tag's geometry when it is valid |
| Draw count: Reach's `m50` has 46,532 structure parts before objects, each drawn in two or three stages, and wgpu on Metal issues about 45,000 draws in 8 ms of one thread | Batch by mesh and material; instance; cull |
| Sampler states of real materials must group into 16 a stage on Metal | Count them over one level's materials |
| Halo 4's MCC surface sampler does not decompile: object surface lighting and every decorator's light depend on it | Read its disassembly beside the 360 body; until then light objects from air probes alone |
| Halo 4 structure with no valid lightmap selects an entry no shader compiles (20 level lightmap tags, two missions) | Read the remaining function; choose what the preview draws there |
| ODST's evidence is thinner than the others': its tool was never opened and its game database crashed | One more round on ODST before its phase |
| No reference pictures of any level | Set aside for now (decision 8); checked by parts and by eye |
| The `object-simulator` branch is 673 commits behind the engine's `master` | A trial merge is textually clean; compile it against today's engine before deciding |

**To settle when its phase is built:** each digest's section 8 lists them
with the function or comparison that settles each. The larger ones are the
decal projection arithmetic (read for Halo CE and Halo 2; still Xbox 360
only for Reach), object shadow bodies on MCC (Halo 4, Reach), Halo 3's
atmosphere numbers against a built map, Halo 2's resource-merge table and
its object-on-object light branch, and Halo CE's rules read only in the 360
build (dead-unit poses among them: 330 of 542 biped placements).

**Outside what tags can give:** Forge maps are map-variant files the kits
do not hold; Halo 4's Forge pieces are lit by a runtime baker; Halo 2
Anniversary has no tags on disk; a retail-only difference would need the
retail binaries.

## Decisions

Taken by the owner on 2026-12-09.

1. **wgpu: yes**, with the Windows and Linux check run first. How that
   check is run is still open: the crate bundles 15 MB of translated game
   shader text, so a public repository's CI would publish it.
2. **Build beside the current preview** under a build feature, and switch
   when every game's object preview matches.
3. **Level logic lives in the blam-tags workspace, where relevant**
   (owner, 2026-12-09, after the branch check below). Read here as: what
   reads tags and computes without a GPU goes in the workspace, on
   `blam-sim` and the generated tag types (proposal 3, plus round 4's
   visibility work: camera leaf and cluster lookup in every collision
   layout, the portal walk, door state, PVS repair, H4 instance-group
   rebuild); drawing, GPU resources and UI stay in Baboon. The
   `object-simulator` branch checked against today's `master` (`2e45a3e`)
   in a detached worktree, merge uncommitted: it needed two `u32` casts
   (`LongFlags`/`LongBlockFlags` changed in `d9082ce`), `[lints]` on its
   five crates and a clippy cleanup; then it builds and passes clippy with
   no warnings, its own tests pass (22), and the engine suite gives 2,029
   passed with only the two held failures (large collision BSP, Docks and
   ghosttown). The branch touches the engine only additively (`api.rs`).
4. **Halo 3 first.**
5. **The default view matches Sapien.**
6. **Halo CE and Halo 2 BSPs: as Sapien shows them.**
7. **Portal visibility is ported, for every game.**
8. **Reference captures: not for now.** Parity with the game is judged
   without them until that changes.
9. **Full feature sets.** Nothing is left out; the order of passes inside a
   game is the implementer's. That brings back in: Halo CE mirrors, weather
   and rain, flocks, Reach's rerender lights and SSAO, instance and object
   imposters, Halo 3's tessellated water path, and Forge (which needs
   map-variant files the kits do not hold).
10. **Local branches in both repos**, committed phase by phase on the
    owner's word; no pull request until the switch.
11. **Halo 2's shaders that ship no source: open.** The owner asked how the
    preview draws Halo 2 bloom today. It is hand-written GLSL made from a
    reading of the engine (`h2/shaders/bloom.frag`), not a translation: the
    bloom shaders have never had source in the kit. Its threshold and
    composite steps agree with the blobs' decode; its downsample and blur
    do not (see `3-h2-carryover.md` section 3.2).
