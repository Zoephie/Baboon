# 00 — Baboon's Model Preview today (2026-12-09)

What `src/app/model_preview` does now, and what in it blocks drawing a whole
`.scenario`. Read-only map of the working tree at `742bf452` (main). No build
or test was run. Paths are relative to `src/app/model_preview/` unless they
start with `src/`, `docs/` or `/`. Line numbers are of that tree.

How it was read: sections 1, 2, 5, 7–10 and the shared renderer were read
first-hand, file by file. The per-game pipelines (section 3's tables, 4, 6)
were mapped by four read-only sub-agents and spot-checked first-hand against
`dx9/pipeline.rs`, `gen3/render.rs`, `gen3/pipeline/{stages,lighting,uniforms,blend}.rs`,
`gen3/state.rs` and `gen3/shaders/{material,defines,definition}.rs`; a claim
checked only by a sub-agent is marked **[agent]**. What nobody read is listed in
section 12.

Sizes: 155,094 lines of Rust in 495 files under `model_preview/`;
`src/core/hlsl` 5,128 lines; `src/core/shader_translate` 1,842 lines.

## 0. One-screen summary

| Question | Answer |
| --- | --- |
| What a scenario preview is | The ticked BSPs' render geometry, each BSP one region, merged into the one vertex and index buffer every preview has (`load/scenario.rs:97-148`) |
| What else of a level is read | Nothing. No lightmap, sky, fog, placed object, decorator, decal, water, light, camera effect: `load_scenario` reads the `structure bsps` block and the BSP tags only |
| Shape of a preview | One `RenderModelPreview`: one vertex buffer (one 88-byte format), one index buffer, batches named by region/permutation strings, one skeleton, one material list, feature lists hung on "object 0..n" (`data.rs:16-79`) |
| Shape of a frame | One `ModelGpuFrame` per paint, one GPU slot per preview, one game pipeline, one camera orbiting the bounds (`frame/mod.rs:132-191`, `renderer/mod.rs:256-317`) |
| Lighting | Each game's "object with no level" path: a constant probe or two default lights; nothing level-derived (section 3) |
| Culling / LOD | None for geometry. Visibility is region, permutation, instance mask and layer toggles (`frame/visibility.rs:44-98`). Decorator sets alone have distance LOD |
| Camera | Orbit about bounds centre + focus offset, fixed 60° lens, depth range tied to the bounds radius (`common/camera.rs:221-278`, `:396-420`) |

## 1. Load path

### 1.1 From a tab to `ModelPreviewData`

| Step | Where | Notes |
| --- | --- | --- |
| State per open tag | `src/app/editor/mod.rs:811` `model_previews: HashMap<String, ModelPreviewState>` | In the kit's view caches; not in the session file (no match in `shell/session*.rs`) |
| Request | `load/jobs.rs:522-688` `maybe_request_model_preview` | Called every frame; starts a worker when `needs_preview_load` (`state.rs:388-401`). Clones the entry, source, name index; snapshots `PreviewLoadSettings` |
| Settings | `load/jobs.rs:438-461` `PreviewLoadSettings` | `campaign_evolved`, `scenario_selection: BTreeSet<usize>`, `weapon`, `ce`, `secondary_weapon`, `equippable`, `game_shaders`, `kit_root`, `detail_level`, `decorator_layout` |
| Worker | `load/jobs.rs:664-686` | `read_opened_tag` then `load_model_preview`; a panic becomes an `Err` message |
| Dispatch | `load/mod.rs:57-86`, `:93-146` | One `TagReader` per load. By group: particle model, `mode`/`mod2`, `impo`, decorator sets, CE object, object family, `coll`/`phmo`, **`sbsp` → `load_structure_bsp`, `scnr` → `load_scenario`**, Unreal model, else `.model` |
| Result | `load/jobs.rs:690-769` `handle_model_preview_loaded` | Dropped if its `request_id` is not the latest or the kit generation moved. Resets variant/region selection, applies `reload_carry` |
| Follow-on jobs | overlays `jobs.rs:70-191`; textures `:880-942`; weapon list `:776-832`; clips (`animation/worker.rs`) | Each a worker keyed by `geometry_id` or `textures_id`; each reply is checked against the id |

`TagReader` (`load/reader.rs:27-47`): the source plus per-load caches: every tag
read (`read: RefCell<HashMap<(String, String, [u8;4]), Result<Arc<TagFile>, String>>>`),
render-method definitions and options, reference shaders, decoded gen3 bitmaps
(`gen3_bitmaps` keyed `(path, image index, sampler kind)`), notes, and the
`ResolveCaches`. It is single-threaded (`RefCell`) and dropped with the load.
`load_once` (`:228-240`) reads a tag without keeping it; the scenario load uses
it for BSPs because "each can run to hundreds of megabytes" (`:223-227`).

Three identities on the data (`data.rs:326-340`): `geometry_id` (this load; the
GPU slot, simulations and function inputs hang on it), `mesh_id` (vertex/index
buffers; changes when overlays merge), `textures_id` (the material list the
resolved textures index).

**Textures are a second job.** `resolve_model_textures(source, kit_root,
&materials, game_shaders)` (`materials/resolve.rs:29-45`) runs on its own worker
with a **new** `TagReader` and new `ResolveCaches`, one material after another,
serially, each inside `catch_unwind` (`:74-92`). The viewport waits for it
(`data.rs:341-345`).

### 1.2 Reloads, live edits, file changes

| Mechanism | Where | What it costs |
| --- | --- | --- |
| Setting change (weapon, Game Shaders, LOD, **BSP ticks**) | `state.rs:418-436` `LoadSettings::is_requested_by` | A whole new load. The old page stays up (`reloading`, then `settling`, `state.rs:199-215`), so two `ModelPreviewData` are alive during it |
| Reload carry | `jobs.rs:739-751` | Region selections and function inputs re-keyed to the new `geometry_id` |
| File change | `jobs.rs:197-222` `reload_previews_reading` | Every job records the loose files it read (`ReadFiles`); a change to any sets `reads_changed` → whole new load |
| Unsaved edits of other tags | `jobs.rs:228-298` | With View > Show Unsaved Edits, reload 0.3 s after edits settle (`UNSAVED_EDITS_QUIET`, `:1056`) |
| Material Editor live edit | `load/live.rs:22-168` | Only the edited shader's materials resolve again (`resolve_model_materials`, `materials/resolve.rs:127-162`), caches kept across edits; the renderer re-uploads only changed images (`TexturePool`, `renderer/slot.rs:712-764`) |
| Overlays (collision/physics) | `jobs.rs:43-57`, `:370-432` | Worker clones the whole preview and appends; `mesh_id` changes, the slot re-uploads both buffers whole |
| Guarded readers | `load/guard.rs:27-51` `feature_into` | Clones everything but vertices/indices before each reader, to roll back on panic |
| Notes | `TagReader::note` (`reader.rs:104-110`), `data.notes`, `RenderCore::notes` (`renderer/core.rs:127-130`) | Shown in the footer (`panel/viewport_size.rs`) |

### 1.3 Scenario and sbsp today, per game

`load_scenario` (`load/scenario.rs:97-148`): lists `structure bsps`
(`scenario_bsp_paths`, `:16-31`); loads nothing until a BSP is ticked
(`:92-96`); for each ticked index `load_once` + `build_sbsp_preview(&tag, true, …)`
(render only), renames every batch's region to the BSP's name with permutation
`default` (`rebrand_preview_region`, `:35-47`), and `merge_preview_append`s it.
A standalone `.scenario_structure_bsp` (`load_structure_bsp`, `:76-90`) also
gets `collision`, `portals` (and `weather` for ASS) regions.

`build_sbsp_preview` (`load/derived/sbsp.rs:28-75`) by tag generation:

| | Halo CE | Halo 2 | Halo 3 / ODST / Reach / H4 (gen3 tag with render geometry) |
| --- | --- | --- | --- |
| Source | `JmsFile::from_scenario_structure_bsp_ce` (`sbsp.rs:34-47`) | `AssFile::from_scenario_structure_bsp_h2` → `ass_to_preview` (`sbsp.rs:48-51`) | `extract_sbsp_render_geometry_meshes` (`sbsp.rs:82-208`). A gen3 BSP with an empty `per mesh temporary` (Campaign Evolved) falls back to the ASS path (`:53-70`) |
| Positions | Yes, ÷100 (`derived/mod.rs:60-63`) | Yes, instance transform applied, ÷100 (`derived/ass.rs:118-126`) | Yes; instances baked through `InstancePlacement::apply` (`sbsp.rs:259-273`) |
| Normals | Authored (`derived/mod.rs:234-244`) | Yes (`ass.rs:127-130`) | Yes, rotated (`sbsp.rs:319`) |
| UVs | **Lost.** JMS vertices carry `uvs`; `append_jms_triangles` keeps position and normal only (`derived/mod.rs:221-248`) | **Lost.** `AssVertex.uvs` exists; only position and normal are copied (`ass.rs:132-136`) | Kept (`sbsp.rs:320`) |
| Tangent / binormal | Lost (zero) | Lost (zero) | Kept, rotated (`sbsp.rs:321-322`) |
| Shader references | **Lost.** One batch for the whole BSP, one default material (`push_derived_surface_batch`, `derived/mod.rs:120-166`) | **Lost.** One empty-path material per ASS material: "the ASS keeps shader basenames, not resolvable tag paths" (`ass.rs:71-81`) | Kept: `materials[i].render method` with its group (`sbsp_preview_materials`, `sbsp.rs:213-237`) |
| Lightmap UVs | Lost (not in JMS) | Lost | **Lost.** blam-tags' `RenderVertex` has `lightmap_texcoord` (`/Users/camden/Source/blam-tags/blam-tags/src/render_model.rs:811-812`); `append_sbsp_mesh` does not copy it (`sbsp.rs:317-325`) |
| Vertex colour | Lost | `AssVertex.color` not copied | **Lost.** `RenderVertex.vert_color` (`render_model.rs:813-814`) not copied |
| Index sharing | None: three new vertices per triangle (`derived/mod.rs:137-148`) | Per mesh object, shared | Shared per mesh |
| Instanced geometry | n/a | Each ASS instance's vertices copied and transformed (`ass.rs:88-137`) | Each instance's mesh **copied again** and transformed (`sbsp.rs:143-178`); no instance transform, name, index or flags kept |
| Cluster identity | Lost | Lost (one ASS object per cluster, then merged by material) | **Lost.** Clusters are iterated (`sbsp.rs:136-142`) but all triangles go into per-material index lists (`:127-133`, `:180-198`) |
| Batches | 1 | One per material per ASS mesh object (`ass.rs:139-183`) | One per material with any drawn triangle, per BSP (`sbsp.rs:180-198`); comment: "one draw call per part would be the slow way to spend a frame" |
| Parts dropped | — | — | `part_draws`: lightmap-only parts, and parts whose material names no shader (`sbsp.rs:334-339`, `load/render_model.rs:291-299`) |
| Transparent sort info | None | None | `sort_position: None` (`sbsp.rs:196`): the part's `sort_position` and `use_region_index_for_sorting` are not carried; a transparent BSP material sorts as one batch spanning the level |
| Drawn with | Solid palette colour only | Solid palette colour only | Textured; with Game Shaders, the material's object passes (skinned vertex type, object lighting) — see sections 3–4 |
| Skinning fields | zero weights = rigid at bind (`data.rs:123-129`) | same | same (`sbsp.rs:323-324`) |

Other fields of the scenario read by the preview: none (`grep` for `scnr`,
`scenario` in `model_preview/` finds only the loader, the card and tests).

## 2. Data model limits

### 2.1 The types

```rust
// data.rs:115-130 — the only vertex format; uploaded as raw bytes
#[repr(C)] pub(crate) struct RenderModelPreviewVertex {
    pub position: [f32; 3], pub normal: [f32; 3], pub texcoord: [f32; 2],
    pub tangent: [f32; 3], pub binormal: [f32; 3],
    pub node_indices: [f32; 4], pub node_weights: [f32; 4],   // 22 f32 = 88 bytes
}
// data.rs:160-182
pub(crate) struct RenderModelPreviewBatch {
    pub region_name: String, pub permutation_name: String, pub material_index: u16,
    pub index_start: u32, pub index_count: u32, pub flat_color: Option<[u8; 3]>,
    pub layer: ModelPreviewLayer, pub outline: BatchOutline,
    pub sort_position: Option<BatchSortPosition>,
}
// data.rs:138-158
pub(crate) struct RenderModelPreviewMaterial {
    pub shader_path: String, pub shader_group: u32,
    pub ce: CeMaterialLook, pub h2: H2MaterialLook,
    pub object: u8,          // 0 = the opened object, then attached objects in order
    pub surface: String,
}
```

`RenderModelPreview` (`data.rs:16-79`) holds, once each: `regions`, `vertices`,
`indices: Vec<u32>`, `batches`, `materials`, `markers`, `nodes` (one skeleton),
`errors`, one `bounds_min/max`, `weapon_ik`, `joint_limits`, `particles`,
`cloth`, `instances` (render-model instance placements), `antennas`,
`decorators: Option<Arc<DecoratorSet>>`, `decorator_stream`, and one features
struct per game (`h2`, `gen3`, `h3`, `reach`, `h4`, `ce`).

Extra per-vertex data rides in **parallel streams**, not in the vertex
(`common/streams.rs:22-53`):

```rust
pub(in crate::app::model_preview) trait VertexStream: Sync {
    fn kind(&self) -> VertexStreamKind;               // Dx9Prt | Gen3Prt | Decorator
    fn present(&self, preview: &RenderModelPreview) -> bool;
    unsafe fn upload(&self, gl: &glow::Context, preview: &RenderModelPreview, buffer: glow::NativeBuffer);
    fn pad(&self, preview: &mut RenderModelPreview, count: usize);
    fn append_attached(&self, preview: &mut RenderModelPreview, attached: &RenderModelPreview, count: usize) { self.pad(preview, count) }
}
```

There are three (`load/games.rs:411-417`), and all three upload into the slot's
one `prt_buffer` (`renderer/slot.rs:456-459`). This is the existing place a
lightmap-UV or vertex-colour stream would go; today none exists.

### 2.2 Limits, with where they bite

| Limit | Where | Effect at level scale |
| --- | --- | --- |
| One vertex format, 88 bytes, skinning floats on every vertex | `data.rs:115-135`; layout wired by hand in `renderer/program.rs:108-146` | 2 M structure vertices = 176 MB on the GPU and again on the CPU (the preview keeps `vertices` for picking and re-upload); 32 of the 88 bytes are zero weights |
| `material_index: u16` | `data.rs:164`; merges refuse past it (`load/merge.rs:92-96`) | A merge that would pass 65,535 materials is **silently dropped** (`merge_preview_append` returns, `merge.rs:23-25`). Materials are appended per BSP and per object without de-duplication (`merge.rs:26`), so N objects × their materials counts against it |
| `object: u8` owner | `data.rs:154`; 0 opened, 1 right hand, 2 left hand (`load/object.rs:120`), 3.. variant children (`weapons/variants.rs:18`, `:106` stops at 255) | 255 objects at most can have their own functions / change colours |
| Batches keyed by `String` names | `data.rs:162-163`; visibility looks each up in `HashMap<String, ModelRegionSelection>` per batch per frame (`frame/visibility.rs:78`) | Per-frame string hashing per batch; attached objects' regions are renamed `"<name>: <region>"` (`merge.rs:221`, `:237`) to stay unique |
| One skeleton, one bone palette | `nodes` (`data.rs:43`); `MAX_PREVIEW_BONES = 256` (`renderer/program.rs:14`); uniform `u_bones[768]` (`renderer/shaders/model.vert`); `posed_node_matrices` returns `None` past 256 nodes (`animation/skinning.rs:104`) | No second animated object. An attached object is rigidly bound to **one parent node** (`merge.rs:199-206`) |
| No per-object transform | Attached geometry is moved on the CPU into the parent's bind space (`attach_point`/`attach_vector`, `merge.rs:200-204`) | Placing N objects means baking N copies of their vertices; none could then animate or move |
| One instance mask of 128 | `RenderModelInstances` `u128` masks (`data.rs:90-104`, `frame/visibility.rs:72-76`) | Render-model instances only; unrelated to BSP instanced geometry |
| Index type | `Vec<u32>`, `draw_elements(…, UNSIGNED_INT, …)` (`renderer/core.rs:997`); appends refuse past `u32::MAX` vertices (`common/geometry.rs:28-45`) | Not a limit at level scale. `model_draw_range` caps one batch at `i32::MAX` indices (`gl/buffer.rs:4-18`) |
| One bounds box | `bounds_min/max` (`data.rs:48-49`) | Camera fit, grid spacing, depth range and particle ground all derive from it |
| Whole-buffer uploads | `upload_geometry` (`renderer/slot.rs:437-463`): `buffer_data` of all vertices and all indices, `STATIC_DRAW`, on any `mesh_id` change | Ticking one more BSP reloads every ticked BSP and re-uploads everything |
| Batch has no bounds | `RenderModelPreviewBatch` has none; Inspect computes them per view (`viewport/inspect.rs:76-88`) | Nothing to cull by |
| Feature lists per preview | `particles`, `cloth`, `antennas`, each game's lights/flares/effects (`data.rs:55-78`), each item carrying an owner `u8` and a marker/node of the one skeleton | See section 6 |

### 2.3 How attached and held objects are merged in

| Step | Where |
| --- | --- |
| A unit's weapons: primary owner 1, secondary owner 2 | `load/object.rs:99-144` → `weapons/attach.rs:16-108` `attach_weapon` |
| A variant's child objects: owners from 3 | `weapons/variants.rs:17-18`, `:104-108` |
| Fold: read the attached object's own features with a `LoadCx { reader, object, owner, markers, frame, name }` (`load/cx.rs:10-17`), choose its instances by its variant, then `merge_attached` | `weapons/attached.rs:31-85` |
| `merge_attached`: vertices transformed parent-marker ∘ child-marker⁻¹ and **re-bound to the parent's node with weight 1**; indices and materials offset; `material.object = owner`; regions renamed | `load/merge.rs:172-249` |
| Its functions and change colours kept beside the geometry | `AttachedObject { owner: u8, functions, change_colors: [[f32;3];4] }` (`weapons/attached.rs:126-132`), in `ModelPreviewData::attached` (`data.rs:363`) |
| CE objects have their own path | `ce/object.rs` `load_ce_object` (`load/games.rs:313-325`) **[agent]** |

### 2.4 How per-object values are addressed each frame

| Value | Storage | Lookup |
| --- | --- | --- |
| Function values, opened object | `ModelGpuFrame::function_values: Option<FunctionValues>` (a name → f32 map) | `function_values_of_object(0)` (`frame/mod.rs:250-261`) |
| Function values, attached | `attached_values: Vec<(u8, FunctionValues)>` | Linear `find` by owner (`frame/mod.rs:257-260`) |
| Change colours | `change_colors` (opened, by selected variant), `attached_colors: Vec<(u8, [[f32;3];4])>`, CE's in `frame.ce` | `change_colors_of_object` (`frame/mod.rs:276-291`) |
| CE outputs A–D | `frame.ce.outputs_of(object)` | `frame/mod.rs:228-235` |
| Slider inputs | `state.function_inputs` keyed by `geometry_id` and name; CE keyed `(geometry_id, object)` (`state.rs:331-334`) | — |
| Animation | One `PreviewAnimationPlayback` on the state (`state.rs:151`), one pose → `frame.bones: Option<Arc<Vec<[f32;4]>>>` (`frame/mod.rs:162-164`) | `animation_skinning_rows` every frame (`animation/skinning.rs:81-94`) |
| Region/permutation picks | `state.region_selections: HashMap<String, ModelRegionSelection>` (`state.rs:51`) | By region name |

A material reaches its object's values by `materials[i].object` every time
(`frame/mod.rs:228-271`).

### 2.5 Every place that assumes "one opened object plus a few attached"

1. `RenderModelPreviewMaterial::object: u8`, owners 0/1/2/3.. (`data.rs:152-154`).
2. `ModelPreviewData`: one `change_colors`, one `object_functions`, one `weapons`, one `default_variant`, `attached: Vec<AttachedObject>` (`data.rs:350-363`).
3. `ModelGpuFrame`: one `bones`, one `function_values`, one `change_colors`, one `camera`, one set of look toggles (`frame/mod.rs:132-191`).
4. `PreviewMemo` entries keyed by owner `u8` (`data.rs:410`, `:427-452`).
5. `ModelGpuSlot`: one VAO, one vertex buffer, one stream buffer, one index buffer, one grid, one `SlotSimulations`, one material texture list, one decorator buffer set (`renderer/slot.rs:179-239`).
6. `SlotSimulations`: one particle field, cheap field, strip field, effect onsets, cloth field, antenna springs per slot, all restarted together (`renderer/slot.rs:141-154`).
7. `merge_attached` binds a whole object to one node of the one skeleton (`load/merge.rs:199-206`).
8. Camera fit, grid, depth range, particle ground from the one bounds (`common/camera.rs:141-155`, `renderer/grid.rs:14-58`, `renderer/slot.rs:796-798`).
9. `ModelPreviewState`: one variant, one region map, one weapon pair, one animation, one pose (`state.rs:50-51`, `:73-75`, `:151`, `:58`).
10. The Model Setup sidebar's cards (Permutations, Weapons, Effects, Object Functions) are the opened object's (`panel/functions.rs:20-80`).
11. Each game's renderer keeps per-slot state for "the model in the slot" (`GameRender::slot_released`, `renderer/game.rs:39-42`); see section 3.
12. Each game's lighting is one probe / one light rig per frame; self shadow is one map around the one model (section 3).

## 3. Renderer

### 3.1 Shared structure

```rust
// renderer/game.rs:13-19, :31-56
pub(in crate::app::model_preview) struct FrameCx<'a> {
    pub gl: &'a glow::Context, pub frame: &'a ModelGpuFrame,
    pub core: &'a mut RenderCore, pub slot: usize,
}
pub(in crate::app::model_preview) trait GameRender {
    fn begin(&mut self, _frame: &ModelGpuFrame) {}
    unsafe fn prepare(&mut self, cx: &mut FrameCx<'_>);
    unsafe fn shade(&mut self, cx: &mut FrameCx<'_>);
    unsafe fn slot_released(&mut self, _gl: &glow::Context, _slot: usize) {}
    unsafe fn finish(&mut self, cx: &mut FrameCx<'_>);
}
// renderer/game.rs:60-67
pub(super) struct GameRenders {
    plain: common::plain::PlainRender,
    ce: Dx9Pipeline<ce::render::CeGame>,   h2: Dx9Pipeline<h2::render::H2Game>,
    h3: Gen3Pipeline<h3::render::H3Game>,  reach: Gen3Pipeline<reach::render::ReachGame>,
    h4: Gen3Pipeline<h4::render::H4Game>,
}
```

The route is by `preview.game`, else gen3 if the tag is gen3, else plain
(`Route::of`, `renderer/game.rs:168-183`). ODST draws through `h3`.

One renderer per GL context, in a thread-local (`renderer/mod.rs:28-40`,
`:201-216`); the viewport and the snapshot share it.

**GPU slots** (`renderer/slot.rs:45-137`, `:179-239`):

| Fact | Where |
| --- | --- |
| One slot per `geometry_id` on screen; the table grows as previews show | `ModelSlotTable::acquire`, `slot.rs:76-111` |
| "On screen" = drawn this UI frame or the last (`ON_SCREEN_FRAMES = 1`) | `slot.rs:21-31` |
| Eviction: a new model takes an empty slot, else the **off-screen slot drawn longest ago**; only if all are on screen is a slot added | `slot.rs:95-110` |
| A closed preview's slot is emptied once off screen (weak `Arc<RenderModelPreview>`) | `slot.rs:113-127`, `release_model` `:350-395` |
| A slot holds | VAO, vertex buffer, stream ("prt") buffer, index buffer, grid VAO/buffer, `sort_points`, `particle_ground`, `materials: Vec<MaterialGlTextures>`, two `TexturePool`s, flare/antenna/volume/strip/particle/cheap textures, `gen3_textures`, flare occlusion queries, `decorators: Option<DecoratorBuffers>`, `simulations` |
| Taking a slot re-uploads everything and restarts every simulation | `renderer/core.rs:306-315` |
| Texture pools are **per slot**, keyed by the decoded image's `Arc` address | `slot.rs:216-217`, `:654-701` |

**Shared frame steps** (`ModelGlRenderer::paint`, `renderer/mod.rs:256-317`):

| # | Step | Where |
| --- | --- | --- |
| 0 | Scissor to the pane, clear colour (background) and depth 1.0 | `paint_model_gl`, `renderer/mod.rs:124-134` |
| 1 | `game.begin` | `:257` |
| 2 | Release closed slots; acquire the frame's slot (upload geometry if new or `mesh_id` changed; `sync_textures`) | `:262-273`, `core.rs:288-318` |
| 3 | `game.prepare` | `:274-280` |
| 4 | `begin_scene`: with Game Shaders, bind the scene target (colour texture `RGBA8`, or `RGBA16F` for a snapshot; `DEPTH24_STENCIL8` renderbuffer), clear | `core.rs:748-802`, `gl/target.rs:400-446` |
| 5 | `begin_drawing`: shared program, camera uniforms, bones, depth LESS, cull, then the **grid** (depth-written lines) | `core.rs:325-429` |
| 6 | `game.shade` when the mode shades | `:294-303` |
| 7 | Wireframe over it, shared program, `polygon_mode(LINE)` | `core.rs:500-531` |
| 8 | Collision/physics overlays: depth pre-pass, 50% faces, solid edges | `core.rs:541-587` |
| 9 | `game.finish` (sprites, bloom) | `:308-313` |
| 10 | Material Editor highlight: clears depth, own pre-pass | `core.rs:607-669` |
| 11 | `end_frame`: blit scene target to the pane (NEAREST) | `core.rs:677-690`, `:828-860` |

Scene targets are kept per size, three sizes at most (`SIZED_TARGETS_KEPT`,
`core.rs:1063-1076`). The shared program (`renderer/shaders/model.vert/.frag`)
draws Solid/Textured/Wireframe with a four-term view-space light rig that
follows the camera (`renderer/program.rs:80-84`) and six texture slots
(`materials/slots.rs:21-40`). Its vertex prelude (camera uniforms, `u_bones`,
`skinned_pose`, `clip_position`) is spliced into the game passes
(`model_vertex_prelude`, `renderer/program.rs:29-36`).

`draw_batches` (`core.rs:934-1000`): per visible batch, `bind_material` (6
texture binds + 6 uniform calls, `core.rs:875-929`), one colour uniform, one
`draw_elements`. No sorting by state, no instancing, no multi-draw.

**Snapshot** (`snapshot.rs`, `renderer/snapshot.rs`): the frame on screen drawn
twice more (on black and on white) into half-float targets through the same
`paint`, matted on the GPU; tiles of at most 4,096 px (`renderer/snapshot.rs:27-31`);
bloom built once and held across tiles (`core.rs:77-93`).

### 3.2 Pass order per family

**dx9 (CE, H2)**: `Dx9Pipeline<G: Dx9Game>` (`dx9/render.rs:10-61`); the order is
`RenderCore::draw_dx9_passes` (`dx9/pipeline.rs:84-217`, first-hand). Every step
is a `draw_dx9_layer` call that loops all batches in `order`; there are 26
layers (`Dx9Layer::ALL`, `dx9/passes/layer.rs:60-88`).

1. Slot batches whose materials have no passes (`dx9/render.rs:39-44`).
2. With Active Camo: frame copy, `ActiveCamo`, skip to 9 (`pipeline.rs:95-104`).
3. Frame copy; texaccum (`Texaccum`, `LightAlbedo`; H2) into its own target sharing the scene depth (`dx9/draw.rs:470-536` **[agent]**).
4. Lightmap layer: `Lightmap` with Default Lights, else `ObjectLightmap` (`pipeline.rs:110-111`); then `Prt`.
5. Self shadow on the object path: caster + mask → stencil, then 4 again with `SHADOWED_LIGHT` where stencil = 1 (`:113-137`).
6. `Environment`, `SelfIllumination`, `Overlay` (`:138-144`).
7. Default lights: per `DEFAULT_LIGHTS` entry `LightDiffuse`, `LightSpecular` (`:145-172`).
8. `game.lights` (H2's point and gel lights; CE none) (`:174-182`); `Hologram`.
9. Transparents in `draw_order`, then shields (`:191-210`).
10. `finish`: sprites, then bloom (H2 only) (`dx9/render.rs:51-61`).

**gen3 (H3/ODST, Reach, H4)**: `Gen3Pipeline<G: Gen3Game>` (`gen3/render.rs:298-395`);
the order is `Gen3State::draw` (`gen3/pipeline/stages.rs:613-734`, first-hand):
`begin_frame` (targets, texture upload, cloth, batch gather) → `albedo_pass` →
`albedo_decals` → `game.after_albedo` → `game.self_shadow` → `static_lighting`
(inline lights, opaque `gen3_lit_pass`, `game.after_opaque`) → `dynamic_lights` →
`game.screen_lights` → `begin_transparents` → `copy_scene_behind` → camo →
`blended_transparents` → `shield_impact` → `game.shield` → sprites,
`late_sprites` → bloom → `game.composite` → `finish_picture`. The games differ
only through `trait Gen3Game`'s hooks (`gen3/render.rs:78-293`; only `bloom`
and `composite` lack defaults) and `trait Gen3PassHooks`
(`gen3/pipeline/hooks.rs:13-88`).

Gen3 targets (`gen3/pipeline/targets.rs:9-44`, formats `:92-127` **[agent]**):
albedo + normal `RGBA16F` (MRT), accumulation `RGBA16F`, scene_copy `RGBA16F`,
`behind` and `picture` `SRGB8_ALPHA8`, distortion `RG16F`, depth copy
`DEPTH24_STENCIL8` texture. The albedo and accumulation framebuffers attach the
scene's depth-stencil renderbuffer. Pooled by size in `core.gen3_targets`, shared
by the three gen3 pipelines.

### 3.3 Game × stage

**[agent]** except cells citing `dx9/pipeline.rs`, `gen3/pipeline/{stages,lighting,blend,uniforms}.rs`, `gen3/materials/prepare.rs:25,127-131`, `h4/materials/mod.rs`, which were checked first-hand.

| | Halo CE | Halo 2 | Halo 3 / ODST | Reach | Halo 4 |
| --- | --- | --- | --- | --- | --- |
| Albedo / prepass | None; model pass goes straight to the scene | texaccum target (`Texaccum`, `LightAlbedo`) | `albedo` entry, opaque materials, to albedo+normal (`stages.rs:861-875`); decal-definition materials blended into albedo (`:882-919`) | Same | `albedo` technique, only when the shader also has `static_probe` (`h4/materials/resolve.rs:370-373`) |
| Static lighting entry | `ShaderModel(…)` from the kit's `model_common.h` in the `Lightmap` layer (`ce/shaders/model.rs:78-99`); lighting is per vertex in the hand-written `CeModel` stage (`dx9/stage/ce.rs:22-41`) | The template's lightmap-layer passes at implementation 3 (Default Lights) or 2 (`ObjectLightmap`) (`h2/shader/layers.rs:59-88`); `Prt` for PRT models | First the definition lists of `static_sh`, `static_per_vertex`, `default`, else `albedo` (`prepare.rs:25`, `:127-131`); `static_prt_ambient/linear/quadratic` per batch with PRT (`blend.rs:185-206`) | Same list; blended: `single_pass_single_probe` (`prepare.rs:136-144`) | `static_probe`; blended: `single_pass_single_probe` (`h4/materials/mod.rs:1-7`) |
| Light it reads | `AMBIENT` 0.2, two directionals (`ce/shaders/base.rs:35-43`) | `DEFAULT_AMBIENT`, `DEFAULT_DIRECT_*`, `DEFAULT_INDIRECT_*` (`dx9/passes/globals.rs:6-16`); key + fill `DEFAULT_LIGHTS` (`dx9/passes/lights.rs:15-27`) | `DEFAULT_PROBE`, 3×9 SH (`lighting.rs:15-25`); dominant light straight down, white, or derived from the probe (`:31-33`, `:55-96`) | `DEFAULT_DUAL_VMF` + an analytical light (`gen3/pipeline/exposure.rs:11-27`, `reach/lighting.rs:31-90`) | Default vMF lobes, a cleared SH probe (`h4/lighting.rs:13-27`); sun, analytic light, gobo, lightmap flags 0 (`:200-206`) |
| Dynamic lights | The object's `light` attachments and effect lights; the 2 strongest per object, in the vertex stage (`ce/lights/point.rs:19-53`) | Point and gel lights; each redraws its light layers over every batch (`h2/lighting.rs:22-118`) | `dynamic_light` entry, one additive pass per light over every batch (`h3/light_pass.rs:14-52`) | Inline `simple_lights` (≤ 6) and screen-space `light_apply*` full-screen passes (`reach/light_pass.rs:31-250`); `dynamic_light` compiles but nothing draws it | Screen-space, explicit shaders 187 / 204 (`h4/light_pass.rs:71-159`) |
| Shadows | None in effect (`CeModel` passes are excluded, `dx9/resolved.rs:23-31`) | One 2,048² `DEPTH24` map over a box on the preview bounds, stencil mask (`dx9/shadow.rs:16`, `:97-128`) | The same map at 512² and a hand-written apply (`h3/shadow.rs:18`, `:57-88`) | `shadow_generate` to a 32–1,024² map over the bounds sphere, `RGBA8` mask (`reach/shadow_pass.rs:38-163`) | `shadow_generate` to a 264² variance map, light straight down (`h4/shadow.rs:19`, `:142-143`) |
| Transparents sort | Per batch by `sort_position`, in one list with effect sprite groups (`ce/draw/transparents.rs:44-77`) | Per batch centroid; all skinned batches share the model's mean (`dx9/draw.rs:231-301`) | Per batch: `sort_layer`, then view distance of `sort_position` or the posed centroid (`gen3/pipeline/sort.rs:53-146`, `stages.rs:1056-1062`) | Same | Same; no part rule carried (`load/render_model.rs:305-309`) |
| Post | None | Bloom at ¼ size, `RGBA8` (`h2/bloom.rs:23-32`, `:128-222`) | Fixed exposure 0.669 (`lighting.rs:28`); 6-level bloom; hue/saturation, tone curve, sRGB (`h3/bloom.rs:10-31`, `h3/composite.rs:15-78`) | Exposure from the object's own screen effects; 8-pass bloom; ×8, gamma, noise (`reach/bloom.rs:12-20`, `reach/composite.rs:75-171`) | Fixed +1 stop; 7-surface bloom; filmic curve; 3D colour grading (`h4/lighting.rs:29-55`, `h4/composite.rs:121-177`) |

Consequence for a BSP today (from the code, not from a shot): a gen3 BSP's
materials go through this same object path: the skinned vertex compile with zero
weights, the object lit entry under the default probe, no PRT stream, and the
self shadow (off by default) from a box over the whole preview.

### 3.4 "No level" stand-ins

Every lighting input is a constant in the source. **[agent]** except the H3 rows (`lighting.rs`, `uniforms.rs:138-198` first-hand).

| Game | Stand-in | Where |
| --- | --- | --- |
| CE | Fog constants zero (`c_fog_color_correction_*`, `c_fog_color`); effect sprites' fog 1 | `ce/shaders/model.rs:140-153`; `ce/draw/effect_gl.rs:8` |
| H2 | `LIGHTMAP object …` externs built from the `DEFAULT_*` constants, unknown externs `[0,0,0,1]`; `v_fog = 1`; camera feeds black | `h2/shader/constants.rs:31-60`; `dx9/stage/shaders/stage.vert:64,73` |
| H3/ODST | `v_atmosphere_constant_1 = [0,0,0,-1]` (scattering skipped); `dynamic_environment_blend = [1,0,0,0]`; `simple_light_count = 0`; `g_exposure = [0.669,128,1,1]` | `gen3/pipeline/uniforms.rs:171-185` |
| H3/ODST | Both dynamic environment maps = `shaders\default_bitmaps\bitmaps\default_dynamic_cube_map` | `gen3/materials/parameters.rs:53-64` |
| gen3 | Every 2D-array sampler ("light probes, the dominant light's intensity, water") bound to a black array; every buffer sampler ("per-vertex light probes, which only level geometry's `static_per_vertex` reads") unbound | `stages.rs:556-563` |
| H3 | Bloom constants hard-coded with a comment naming `globals\default.camera_fx_settings`; no camera fx tag read | `h3/bloom.rs:10-17` |
| Reach | Bounce light 0, shadow mask 0, wet 0, cube blend `(0,0,0,1)`, bloom constants from the default camera fx | `reach/lighting.rs:166-221`; `reach/bloom.rs:12-20` |
| H4 | Exposure, self-illum exposure, filmic curve, bloom copied from one level's camera fx (`m80_cam_fx_global`); colour grading from `globals\defaults\default`, else a white volume; direct-light floor 0.3; shadow light straight down | `h4/lighting.rs:29-55`, `:211-230`; `h4/shadow.rs:24-27`, `:117-119` |
| All | "Light Follows Camera": the probe / light turned about the vertical to the viewer's shoulder | `common/camera.rs:79-83`; `lighting.rs:141-149` |
| Decorators | One baked light for every placement (`DEFAULT_PROBE` toward its dominant light × the card's Light); ground `[0.5;3]`; sun `[0,0,1]`, white; H2 lightmap colour 0.5; CE 0.6 | `decorators/gpu.rs:146-152`, `:600-621`; `decorators/halo2/geometry.rs:43-55`; `docs/model-preview.md:89` |

### 3.5 Per-draw cost inside the game passes

**[agent]**

| Work | Per | Where |
| --- | --- | --- |
| gen3 `draw_pass`: `use_program`, a string `match` over every uniform, location lookups, linear scans of change colours and animations, `BTreeMap` gets | batch × pass × uniform | `stages.rs:342-492` |
| gen3 `Nodes`: allocate and upload 257 × 3 `vec4` | batch × pass | `gen3/pipeline/uniforms.rs:486-500` |
| gen3 each `p_lighting_constant_N` recomputes the frame's lighting constants | batch × pass × constant | `uniforms.rs:145-156` |
| gen3 opaque batch: albedo + lit + shadow passes + one per H3 light | batch × (3–5 + lights) | section 3.3 |
| dx9 `bind_dx9_uniforms`: about 25 uniforms, the whole bone palette, texture rows, every pixel constant; nothing skipped when the program or material repeats | batch × pass | `dx9/draw.rs:803-899` |
| dx9 layer call: about 10 per frame, each over all batches; `dx9_camo_on` walks every material per call | layers × batches | `dx9/pipeline.rs:106-189`, `dx9/draw.rs:374-378` |
| dx9 `prepare_dx9_programs`: materials × 26 layers × passes, every frame | materials | `dx9/draw.rs:427-466` |
| No sort by program or material, no instancing but decorators and H4 particles | — | `stages.rs:583-599`, `decorators/gpu.rs:459`, `h4/effects/gl.rs:537` |

## 4. Shader translation

**[agent]** except the gen3 vertex-type and lit-entry rows (first-hand).

| | Halo CE | Halo 2 | H3 / ODST / Reach | Halo 4 |
| --- | --- | --- | --- | --- |
| Pixel source | Kit files `<kit root>\shaders\fx\`: `model_common.h` + nine `.psh` (`ce/shaders/base.rs:11-33`) | Loose `rasterizer\pixel_shaders_dx9\<pass>_<impl>.psh`, named through `shad` → `stem` → `spas` (`h2/shader/resolve.rs:345-357`, `passes.rs:487-523`) | `.hlsl_include` tags (`hlsl`) under `shaders\`; `#include "x.fx"` → a tag (`gen3/shaders/sources.rs:19-31`, `:96-116`); the family from its `render_method_definition` (`definition.rs:87-180`) | The source files each `material_shader` tag embeds (`h4/materials/shaders/mod.rs:1-9`, `:51-91`); explicit shaders from `rasterizer_globals` |
| Translator | `src/core/shader_translate/ce.rs` `translate_fx` | `src/core/shader_translate/h2.rs` `translate` (selects a `#case`) | `src/core/hlsl` (preprocess → parse → typed emit, `#version 410 core`) | Same |
| Vertex stage | Hand-written GLSL per `Dx9VertexStage` (`dx9/stage/`) | Hand-written, picked by the leaf name of the pass's vertex shader; an unknown name fails the pass (`h2/shader/stages.rs:9-55`, `constants.rs:121-122`) | Translated `<entry>_vs` | Translated; the technique's `skinned` pass |
| Entry / defines | The caller names the call (`ShaderModel(i, …)`) | Implementation index per layer; LOD 0 only (`h2/shader/mod.rs:7-9`) | `vertex_type`, `deform`, `entry_point`, category = option (`gen3/shaders/defines.rs:10-36`) | `DX_VERSION=11`, `BLEND_MODE_<mode>`; technique = entry |
| Vertex types | One | One | Table has `s_world_vertex`, `s_rigid_vertex`, `s_skinned_vertex` (`definition.rs:18-22`); **only `VERTEX_SKINNED` is compiled outside tests** (`sources.rs:195,209,223,312`); `VERTEX_RIGID` is `#[cfg(all(test, target_os = "macos"))]` (`definition.rs:11-12`) | Source has `world`, `rigid`, `skinned`, `rigid_boned`, …; only `"skinned"` is translated (`h4/materials/options.rs:138`) |
| Limits | Varyings colour 0/1 + tc0–4, 32 registers, 8 textures (`shader_translate/ce.rs:18-21`) | Varyings colour 0/1, tc0–7, fog (`shader_translate/h2.rs:41-43`) | `Stage { Vertex, Pixel }` only: no tessellation stage (`src/core/hlsl/emit.rs:17-21`) | H4 water left out of the translation test: "reads its triangles from a `StructuredBuffer`" (`shaders/mod.rs:283-306`) |
| Translation cache | `(file, defines)`, per resolve (`ce/shaders/base.rs:98-130`) | None for `.psh`: every pass of every material translates again (`h2/shader/resolve.rs:357-397`) | `PassKey { template, options, entry, own_albedo }` in `Gen3Sources`, **per resolve call** (`sources.rs:48-69`, `:288-317`; `materials/caches.rs:22`) | `caches.h4.shaders[path].passes`, per resolve |
| Program cache | `Dx9Gl.pass_programs` by vertex stage then source hash; per GL context; never removed (`dx9/draw.rs:64-65`, `:345-360`) | Same | By pass address, then a 128-bit source hash; LRU keeps 256 unheld; **one cache per game pipeline**; linked lazily at first draw (`gen3/state.rs:68-73`, `gen3/pipeline/programs.rs:70-181`) | Same |

- **Cost recorded: none.** No translation, link or decode timing is stored or
  asserted. `materials/resolve.rs:22-28` says only that translating the passes
  and decoding their maps "was most of a resolve's time". Because the caches
  die with each resolve, every load of the same level translates every pass
  again; only the linked GL programs survive (by source hash).
- **World vertex type, lightmap UV, vertex colour: none in use.** Vertex
  attributes are the 7 of the one format, PRT at locations 11–13 (gen3) or
  14–15 (dx9), and the decorator stream at 7–10 (`gen3/pipeline/programs.rs:15-28`,
  `renderer/program.rs:152-165`, `decorators/stream.rs:20-50`).
- **Entries never compiled:** `static_per_pixel`, `static_per_vertex_color`,
  `lightmap_debug`, `dynamic_light_cinematic`, water's; the last appear only in
  a name table (`definition.rs:275-297`). H4's own no-level entry,
  `static_per_vertex_color`, "no material shader compiles" (`h4/materials/mod.rs:5-7`).
- **Groups resolved.** CE: `soso`, `senv` (through the model path; "bump is
  lightmap-only in CE", `ce/shaders/resolve.rs:47-51`), `sotr`, `schi`, `scex`,
  `sgla`, `smet`, `swat`, `spla`; anything else is refused (`:194-200`). H2:
  `shad` only (`load/games.rs:470`). H3/ODST/Reach: no list; any group that
  parses as a render method and whose definition lists one of the four lit
  entries, else "no lit entry point" and the plain draw. Special cases: `rmgl`,
  `rmfl`, `rmss`, the `decal` and `screen` definitions. H4: `mat ` only.

**What a new entry point takes, in today's structure**

| Game | Steps |
| --- | --- |
| gen3 (lightmapped world entry, sky) | (1) a pass field on `Gen3Material` and in `compile_passes` (`gen3/materials/prepare.rs:90-104`, `:234-245`); (2) a vertex type in `PassKey` and `Gen3Sources::pass` (`stages()` already takes one, `sources.rs:257-283`); (3) new attributes in `ATTRIBUTES` and a `VertexStream`; (4) names in the frame values, which are `fn(&ModelGpuFrame, &str, [i32;2], f32)` with **no per-draw input** (`uniforms.rs:123-124`) — per-cluster or per-instance constants need the hooks' `draw_values`; (5) texture names in `draw_pass`'s match (`stages.rs:500-544`), and a real array-texture upload; (6) a stage in `Gen3State::draw` or a `Gen3Game` hook |
| CE (lightmapped `senv`) | A new `translate_fx` call within the varying/register limits; a new hand-written `Dx9VertexStage`; a second UV stream; a per-batch lightmap texture — pass textures are per material, the per-batch hook is `Dx9Binds::bind_own_batch` (`dx9/binds.rs:50-58`) |
| H2 (lightmapped structure) | Another implementation index (a new `Dx9Layer` or a parameter); a written stage for every vertex-shader leaf name used; every texture `source extern` handled (an unknown one silently empties the layer, `h2/shader/passes.rs:458-472`); the same UV gap |
| Water | H3's tessellated water has no stage in the emitter; H4's reads a structured buffer |

## 5. Materials and textures

### 5.1 Resolve

`resolve_one_material` (`materials/resolve.rs:175-288`): the extension by the
kit's group names; `reader.load` the shader; then `resolve_own_shader`
(`load/games.rs:442-486`) for a decorator set, an H4 `mat `, any Halo 1 shader
or an H2 `shad` (any other H2 group falls through and fails as "not a
render-method shader", `resolve.rs:199-204`); else the shared render-method path:
definition and options resolved (`:211-236`), five slot maps by parameter name
(`SLOT_PARAMETERS`, `materials/slots.rs:54-60`), then `prepare_gen3_material`
when Game Shaders is on (`:273-286`).

`MaterialTextures` (`materials/textures.rs:73-111`): `slots: [Option<TextureImage>; 6]`,
`detail`, `dx9_layers: [Vec<Dx9DrawPass>; DX9_LAYER_COUNT]` (+ `own_dx9_layers`),
`gen3: Option<Arc<Gen3Material>>`, `shield_only`, `never_shield`, error strings.

A `Gen3Material` (`gen3/shaders/material.rs:60-97`) has **fixed pass fields**:
`albedo`, `lit`, `fringe`, `prt: [Option<_>; 3]` (`static_prt_ambient/linear/quadratic`),
`camo`, `shadow_generate`, `dynamic_light`, plus `blend`, `values`, `textures`,
`change_colors`, `animations`, `shield`, `decal`, `decorator`. `gen3_lit_pass`
picks `prt[kind]` by the first vertex's PRT kind, else `lit`
(`gen3/pipeline/blend.rs:185-206`). There is no field for a lightmapped entry.

### 5.2 Decode and upload

| Fact | Where |
| --- | --- |
| Slot maps (Textured mode and the fallback): decoded to RGBA8, **longest edge 1,024** (`MAX_TEXTURE_EDGE`), mips generated by GL | `materials/binding.rs:107-120`, `materials/slots.rs:62-67`, `gl/texture.rs:98-104` |
| Pass maps (`decode_image`): 2D through the same 1,024 thumbnail path; cubes and volumes/arrays at full size through `decode_to_rgba8` | `materials/resolve.rs:303-356` |
| Gen3 bitmaps: `(Arc<Image>, ImageTexels, Option<Arc<[Image]>>)`; the tag's stored mips are used only when the top level was decoded at the tag's own size, else generated | `gen3/materials/bitmap.rs:12-64`, `:112-165` |
| Every decode is **to 8-bit RGBA on the CPU**. No BC/DXT upload, no float or half-float texture upload | `blam_tags::bitmap::decode::decode_to_rgba8` at every site above |
| GL formats: `RGBA8`, `SRGB8_ALPHA8`, `RGBA8_SNORM` (signed formats, bias removed) | `gl/texture.rs:186-195`, `common/image.rs:51-102` |
| Shapes: 2D, cube (`TEXTURE_CUBE_MAP`, seamless on), 3D; a 2D array only for the cheap particles' render texture | `common/image.rs:9-23`, `gl/texture.rs:247-415`, `renderer/slot.rs:502-511` |
| Samplers: the bake's address + filter + anisotropy applied as texture parameters (not sampler objects), so a wrap mode is part of the texture | `gl/texture.rs:142-173`; pool key includes `repeat_x/y` (`renderer/slot.rs:667`) |
| A8 uploads as black + alpha; Y8/AY8 as red where the game says | `gen3/materials/bitmap.rs:66-96`, `:148-162` |

### 5.3 Sharing and memory

| Scope | Shared? | Where |
| --- | --- | --- |
| Decodes within one resolve | Yes: `ResolveCaches::bitmaps` by `(path, image)`, `dx9_images` by `(path, kind, image)`, `TagReader::gen3_bitmaps` | `materials/caches.rs:16-43`, `load/reader.rs:179-194` |
| Between the load and the texture resolve | **No**: the resolve makes its own `TagReader` and caches | `materials/resolve.rs:37-38` |
| GL textures within a slot | Yes, by image address (`TexturePool`) | `renderer/slot.rs:712-764` |
| GL textures across slots / previews | **No**: the pools are fields of `ModelGpuSlot` | `renderer/slot.rs:216-217` |
| Programs | Per GL context (dx9) or per game pipeline (gen3) | section 4 |
| CPU copies | The decoded `Arc<Vec<u8>>` stays alive in `ModelPreviewData::textures` for the preview's life, and again in the pool beside its GL texture | `data.rs:345`; `renderer/slot.rs:709-711` |

Arithmetic, not a measurement: one 1,024² RGBA8 map with mips is 5.6 MB on the
GPU and 4 MB on the CPU. 1,000 distinct maps at that size is about 5.6 GB + 4 GB.
No texture budget, streaming or eviction exists below slot level.

## 6. World-ish features, by game

**[agent]** except the gen3 atmosphere, array-sampler and `Gen3Material` rows.

| Feature | Halo CE | Halo 2 | H3 / ODST | Reach | Halo 4 |
| --- | --- | --- | --- | --- | --- |
| Lightmap sampling | None; the `Lightmap` layer is constant-lit | None; lightmap-layer passes run on fallback implementations with constant externs; lights flagged "lightmaps only" are dropped (`h2/lights/light.rs:91-99`) | None; array samplers black | None; per-vertex probe buffer unbound | None |
| Sky | None | None; `*_sky` vertex-shader names map to the plain stages (`h2/shader/stages.rs:16-21`) | None | None | None |
| Fog / atmosphere | Zeroed constants | `v_fog = 1` | Switched off by constant | Same | Effects' fog 0 (`h4/effects/gl.rs:583-585`) |
| Water | `swat`: opacity + reflection passes, "without its ripples" (`ce/shaders/special.rs:71-152`) | A static `Water` stage for `water_pool*` vertex shaders, reading the frame copy (`h2/shader/stages.rs:34`). `h2/liquid.rs` is the `liquid` beam tag, not water | Nothing drawn | Nothing | Nothing |
| Cubemap selection | The shader's own map | The shader's own | One default cube for both dynamic maps | Same (`gen3/materials/resolve.rs:100-133`) | The material's own textures |
| Weather | None | None | None | None | None |
| Decals on structure | None (a depth bias on decal-flagged shaders) | None | Only decal-definition materials on the model's own parts | Same | `IS_DECAL` materials likewise |
| Decorators | An opened `dobc`: quads baked into the vertex buffer + stream | An opened `DECR`: baked + stream; a model class is **one batch per placement** (`decorators/halo2/geometry.rs:171-189`) | An opened set, GPU-instanced | Instanced + LOD | Instanced + LOD |
| Particles / effects | `effect` and `pctl` simulations in `CeSlot` (`ce/slot.rs:19-27`); pools 1,024 / 512 | Shared CPU `ParticleField` | Shared | Shared + cheap particles (one pool of 8,192, ≤ 200 emitters, `particles/cheap/field.rs:20-34`) | Through the particle's own material (`h4/effects/particle_pass.rs`) + cheap |
| Lights | 2 per object (section 3.3) | Point + gel, unbounded list | `H3Light` from `ligh` attachments and effect parts, sphere or frustum, optional gel, no shadow (`h3/lights.rs:284-545`) | `light` (screen-space / inline; rerender lights not built) and `cheap_light` (`reach/lights.rs:36-44`, `:141-170`) | Point and spot, screen-space; gobo and shadow not built (`h4/lights.rs:418-420`) |
| Lens flares | Yes, with occlusion queries | Yes | Yes (`gen3/effects/flares.rs`) | Shared | Own (`h4/flares/`) |
| Light volumes, beams, contrails | Glow, lightning, light-volume widgets; contrails | Light volumes, contrails, liquids | CPU-built profiles; strips (`gen3/effects/`) | Shared | Through materials; tracers (`h4/tracers/`) |
| Antennas, cloth, widgets | Antennas, flags | Antennas, cloth | Antennas, cloth, leaf systems (≤ 64 leaves each, `h3/leaves.rs`) | Antenna springs, cloth | Reach's |
| Screen effects | None | None | Area screen effects, `shader_screen`, ODST VISR and blur (`gen3/effects/screen.rs`, `h3/vision*.rs`) | Exposure stops, blur | Stops unused |
| Shields, camo | Modifier shader | Shield, overshield, camo layers | Shield impact, camo | Own shield, camo | Own shield, camo after the composite |

**Decorators, the one instanced path** (`decorators/`):

| Fact | Where |
| --- | --- |
| `DecoratorBuffers { mesh_id, vertex_array, vertex_buffer, instance_buffer, meshes, packed, blocks, layout, locations, stipple, wind }`, one per slot | `decorators/gpu.rs:155-176`; `renderer/slot.rs:238` |
| A real instance buffer: 16 bytes per placement, `vertex_attrib_divisor(…, 1)`, `draw_arrays_instanced(TRIANGLE_STRIP, …)` | `decorators/instances.rs:41`; `gpu.rs:362-365`, `:459` |
| Record = position compressed in its block's bounds, type, motion, quaternion (× scale), baked light (RGBE / RGBk); a layout each for H3, Reach, H4 | `instances.rs:55-64`, `:163-228` |
| `pack(layout, placements, light, type_count, block_of, block_count)` takes any `&[Placement]`, a per-placement light closure and block assignments | `instances.rs:98-198` |
| `Placement { type_index, position, rotation, scale, motion, tint, ground_tint }` | `decorators/mod.rs:147-159` |
| LOD (Reach/H4): placements gridded into cull blocks; `choose(levels, block, eye, fov)` per block per type per frame, ≤ 2 levels, cross-fade by a stencil stipple; decimation by instance count | `decorators/lod.rs:104-453`; `decorators/stipple.rs:39-196` |
| Draws in the opaque loop of static lighting through the set's explicit shader (H3 `default_vs/ps`; Reach `shaders\decorators\…`; H4 a `material_shader`'s `decorator` pass) | `gen3/shaders/sources.rs:190-200`; `decorators/material.rs:156-250` |
| No per-frame rebuild or upload; cost is blocks × types × ≤ 2 draws | `gpu.rs:405-461` |
| Hardwired to a patch: placements only from `scatter` on flat ground at the origin (`layout.rs:102-157`); one set per preview (`data.rs:61`); one light for all; wind from the globals' default; **every placement is also baked into the shared vertex buffer** for Solid/Textured (`decorators/bake.rs:26-116`); a type is addressed through a batch's region-name string | |
| Count cap 500,000 (`MOST_PLACEMENTS`), warning past 100,000; scatter and bake run on the UI thread | `panel/decorators.rs:17-22` |

No file reads a level's baked decorator placements.

**One object or N instances?** Every feature is a list on the preview whose
items carry `object: u8`, a node of the one skeleton and a bind-space position,
simulated in `SlotSimulations` and placed each frame by `posed_on(node, …,
bones)` (`common/view.rs:17-34`). N instances today means N entries merged into
one preview.

| Feature | Tied to the one object by | Already general |
| --- | --- | --- |
| Particles | Marker + node into one `bones`; one `particle_ground` float; textures per system index; one upload + draw per system (`particles/gl.rs:187-288`) | The field is a `Vec` of systems with their own origin and axes; child runs carry world origins (`particles/sim.rs:304-320`) |
| Effects | Flattened at load onto the object's markers (≤ 16 per location); onsets keyed `(u8, function name)` (`effects/times.rs:399-433`) | Timing and part filters |
| Lights, flares | Marker, node, owner `u8`, object functions | The readers take a `LoadCx` whose `frame` closure maps a marker to a place (`load/cx.rs:10-17`) |
| Antennas | One `buffer_data` of 4 vertices + draw per link (`common/sprites.rs:362-406`) | The spring step |
| Cloth | `first_vertex` in the shared buffer, rewritten with `buffer_sub_data` every frame; ≤ 121 vertices (`cloth/rules.rs:4-10`) | The solver |
| Skinning | One `nodes`, one `bones`, one playback | The pose and row builders |
| Functions | Owner `u8`; a fresh `HashMap<String, f32>` per object per frame (`functions/evaluate.rs:175-214`) | The evaluator |
| Per-game slot state | `GameSlots<S>` keyed by slot and upload count (`common/slots.rs:14-51`) | — |

## 7. Camera and viewport

| Fact | Where |
| --- | --- |
| State: `scale`, `yaw`, `pitch` (clamped ±1.45 rad), `focus: [f32;3]` (offset from the bounds centre), `perspective: bool` | `state.rs:160-167`, `viewport/mod.rs:362-363` |
| Orbit = drag; pan = middle or Shift-drag (moves `focus` in world space); wheel = zoom toward the pointer | `viewport/mod.rs:324-390` |
| Zoom bounds: `MAX_PREVIEW_SCALE = 500`; least = whatever pulls back to `WIDEST_PREVIEW_VIEW = 10,000` world units | `common/camera.rs:119-131` |
| Lens: fixed 60° across the shorter side; the eye sits at `1.1·radius / tan 30°` in scaled units, so **zoom is a dolly toward the orbit point**. No free eye position, no roll, no FOV control | `common/camera.rs:48-62`, `:383-394` |
| Near plane: 5% of the eye-to-orbit distance (`PERSPECTIVE_NEAR_FRACTION`) | `common/camera.rs:64-69` |
| Far plane: `PREVIEW_RENDER_DISTANCE = 8` depth windows, a window being `depth_radius·scale·1.05` with `depth_radius = max(radius + focus length + pose reach, 1.1·radius/scale)` | `common/camera.rs:71-75`, `:253-272`, `:407-417`, `:437-446` |
| Depth buffer: `DEPTH24_STENCIL8` renderbuffer (scene), `DEPTH_COMPONENT24` (shadow maps, the harness); the comment on the near fraction records depth fighting "at the deepest zoom on a level" at 1% | `gl/target.rs:422`, `:62-65`; `common/camera.rs:64-69` |
| What the shaders get: **no matrix** in the shared program and the dx9 passes — `u_center`, `u_scale`, `u_angles`, `u_clip_scale`, `u_clip_offset`, `u_depth_scale`, `u_depth_map`, `u_perspective` (`ModelGpuCamera`, `common/camera.rs:10-30`; `renderer/shaders/model.vert`) | Gen3 passes get a real 4×4 built from those (`view_projection`, `gen3/pipeline/uniforms.rs:85-114`) and `Camera_To_World` (`:221-236`) |
| Direct readers of the camera's fields outside `common/camera.rs` | `gen3/pipeline/uniforms.rs` (16 uses), `dx9/draw.rs` (14), `renderer/core.rs` (12), `reach/shadow_pass.rs`, `h4/effects/gl.rs`, `gen3/shield.rs` (6 each), 11 more files (count by `grep`) |
| Inspect (picking): CPU only. Every vertex is skinned and moved to view space once per view/pose/batch-list change (`PlacedMesh::new`, a `Vec<[f32;3]>` of all vertices), each batch gets a view-space box, then Möller–Trumbore over **every triangle of every batch whose box the ray meets**; cached per pointer pixel | `viewport/inspect.rs:62-169`, `:292-362` |
| Selection highlight: the Material Editor's hovered material, drawn last in the shared program | `renderer/core.rs:607-669` |
| Grid: 33×33 lines on z = 0, spacing 0.1 / 1 / 10 / 100 by bounds radius, centred under the bounds, built once per geometry | `renderer/grid.rs:14-58` |
| Markers, armature, bounding sphere, error reports: egui painter over the GL picture, projected on the CPU with the same camera | `viewport/mod.rs:109-136`, `viewport/markers.rs`, `viewport/bounds.rs`, `viewport/errors.rs` |
| Repaint: 33 ms while `frame.moves()` or the game says something runs on | `viewport/mod.rs:60-66` |

**A fly camera would touch**: `ModelPreviewState`'s four camera fields and
`reset_view` (`state.rs:160-167`, `:305-310`); `PreviewCamera` and
`ModelGpuCamera` (the whole of `common/camera.rs`, whose fit, eye and depth all
derive from the bounds radius); the camera uniforms in `model.vert` and every
pass that splices its prelude; `view_projection`/`camera_to_world`/`eye_position`
/`camera_view_frame` (`common/view.rs:115-123`); `handle_camera_input`; the CPU
projections used by Inspect, markers, armature and the pose gizmo
(`project`, `pointer_ray`, `unproject_beside`, `common/camera.rs:280-371`); the
snapshot's windowed camera (`ModelGpuCamera::windowed`, `:36-45`); and the harness
(`harness/shot.rs:536-547`). **A level-sized depth range** would touch
`gpu_uniforms` and `depth_map_coefficients` (`common/camera.rs:396-446`): near is
5% of the eye distance and far is 8 depth windows, both functions of the bounds
radius and the zoom, into a 24-bit buffer; and `scene_depth_terms` (`:102-109`),
which the sprites' soft-depth fade reads.

## 8. UI and state

| Piece | Where | Notes |
| --- | --- | --- |
| Tab title | `panel/layout.rs:621-631` | `sbsp` → "Structure BSP", `scnr` → "Scenario Geometry" |
| Sidebar cards | `panel/functions.rs:20-80` `draw_setup_body` | Order: **Structure BSPs**, then decorator cards *or* Permutations, Materials, Weapons, and (Game Shaders) Effects, Object Functions |
| Structure BSPs card | `panel/setup.rs:31-60` `draw_scenario_setup` | A wrapped row of checkboxes, one per non-empty reference, labelled by leaf name; hint "Check a structure BSP to load its geometry."; Reset clears the set. Ticking changes `scenario_bsp_selection` → whole reload |
| Per-BSP visibility after load | Permutations card | Each BSP is a region with one `default` permutation (`load/scenario.rs:35-47`) |
| Footer | `panel/viewport_size.rs:60-130` | Vertex and triangle counts (cached per `mesh_id`), load notes, texture notes, Game Shaders notes |
| `ModelPreviewState` | `state.rs:16-197` | Per open tag, per session. Holds the data, load bookkeeping, selections, every toggle, camera, snapshot, Material Editor state |
| Persisted in preferences | `src/app/prefs/mod.rs:344-371` | `model_setup_width`, `model_preview_perspective`, `_unsaved_edits`, `_background`, `_shading`, `_snapshot_scale`. Nothing per tag (no camera, no BSP ticks) |
| Selection | `selection.rs` | Variant → `HashMap<String, ModelRegionSelection>`; default variant by the object's name, `default`, else first (`:15-26`) |
| Snapshot | `snapshot.rs`, `panel/snapshot.rs`, `renderer/snapshot.rs` | Clipboard image with transparent background; scale 0.1–10×; tiled past 4,096 px |

## 9. Performance facts

### 9.1 What is measured and gated

| Tool | What | Where |
| --- | --- | --- |
| `frame_cost_cpu` (`#[ignore]`) | Per frame and target: ms, allocations and seven counters for `build_frame`, `FeatureShown::of`, the gen3 batch gather, particles, cheap particles, strips; CSV to `BABOON_FRAME_COST_CSV`. Asserts no time | `harness/frame_cost.rs:1-27`, `:192-295` |
| Counters | function evaluations, `FeatureShown::of` calls, particle child lookups/scans, IK lookups/scans, `pose::apply` calls | `harness/counters.rs:12-38` |
| Other frame-cost tests | pose drag, H2 pass-program count over 50 models, H2 layer-pass resolve timing (`BABOON_TIMING_LOG`) | `harness/frame_cost.rs:309-436` |
| G-load | A line per field of what each object of `LOAD_SET` loads, against a blessed baseline | `gates/load.rs`, `gates/mod.rs:1-12` |
| G-px, G-sim, G-gl, G-calls | Pixel hash, simulation state, GL state left, GL call log per shot of `PIXEL_SET`; also fails any draw that samples its own target | `gates/pixels.rs:1-60`, `:180-240` |
| G-opt | Enum/flag option names | `gates/options.rs` |
| Sweeps (`#[ignore]`) | Every template × entry × {rigid, skinned} of a family through translation and the driver (`h3_sweep`), H4 equivalents, patch anchors | `harness/sweeps.rs:75-130`, `:203`, `:429`, `:529` |
| Timings recorded in the repo | One preview number: `todo/audit-2026-12/FIXES.md:880` records a cheap-particle fix measured with `frame_cost` (1.25 ms → 0.008 ms a frame); its result files were kept in a scratchpad, not the repo. `refactor/PERF.md:9` has only synthetic UI scenarios with no preview. Nothing for GPU time, loads, translation or a BSP | |

No gate or measurement covers an sbsp or scenario: `LOAD_SET` and `PIXEL_SET`
are objects only (`gates/load.rs:13-40`, `gates/pixels.rs:18-60`).

### 9.2 Culling and LOD

None for model or BSP geometry: `frame/visibility.rs` filters by layer toggle,
instance mask, region enabled and permutation name (`:44-98`). No frustum test,
no cluster/portal visibility, no distance LOD, no occlusion. Decorator sets have
their own per-block LOD (section 6). CE/H2 "Level of Detail" and H3 "LOD Model"
are manual picks (`load/detail.rs`, `load/stand_in.rs`).

### 9.3 Draw calls for a merged BSP today

| Game | Batches | Draws per frame |
| --- | --- | --- |
| Gen3 | Σ over ticked BSPs of (materials with a drawn triangle) (`sbsp.rs:180-198`); the same shader in two BSPs is two materials and two batches (`merge.rs:26`) | Textured: one per batch. Game Shaders: one per batch **per pass** (albedo + lit at least; section 3) |
| H2 | One per material per ASS mesh object; a comment in the picker says "a scenario draws thousands of batches" (`viewport/inspect.rs:218-221`) | One per batch, flat colour |
| CE | 1 | 1 |

### 9.4 Per-frame CPU that scales with batches or objects

| Work | Scales with | Where |
| --- | --- | --- |
| `visible_batch_indices`: per batch a `HashMap<String,…>` lookup by region name and a string compare | batches | `frame/visibility.rs:63-97` |
| `build_frame`: three `Vec<usize>` built per paint (`visible`, `overlay`, `shield`), `without_shield_parts`, `FeatureShown::of` | batches, features | `frame/mod.rs:23-102` |
| `frame.moves()`: every visible batch × every dx9 layer × pass | batches × passes | `frame/mod.rs:295-327` |
| Material Editor hover: `visible.contains(batch)` per highlighted batch | batches² worst case | `frame/mod.rs:105-117` |
| `draw_batches`: 12+ GL calls per batch before the draw | batches | `renderer/core.rs:934-1000` |
| Function values: one map per object per frame; `attached_values` allocates a `Vec` of maps | objects | `frame/functions.rs:139-172` |
| Skinning rows: every node, every frame while posed | nodes | `animation/skinning.rs:81-94` |
| Inspect: all vertices to view space on a view change; all triangles of hit batches on a pointer move | vertices, triangles | `viewport/inspect.rs:69-90`, `:117-169` |
| Footer counts | cached per `mesh_id` | `panel/viewport_size.rs:86-93` |
| Per-game passes, sorts and uniform uploads | batches × passes | section 3.5 |

## 10. Headless shots

`harness/shot.rs` (macOS: CGL; Windows: hidden-window WGL; `harness/mod.rs:5-12`)
renders through the real `ModelGlRenderer::paint` into an `RGBA8` +
`DEPTH_COMPONENT24` renderbuffer framebuffer of `SHOT_SIZE = [1000, 760]`
(`shot.rs:752-776`, `:965`).

| | |
| --- | --- |
| Manual tool | `cargo test --release shot -- --ignored` with `H2_SHOT="<model path>\|<out file>\|<shaders 0/1>\|<lights 0/1>\|<yaw>\|<pitch>"`, several separated by `;` (`shot.rs:5-8`, `:983-1023`). Output: raw RGBA, bottom row first, no header |
| Game | Halo 2 unless `H2_SHOT_CE`, `_H3`, `_ODST`, `_REACH` or `_H4` is set (`shot.rs:76-90`) |
| Kit | The game's tags folder from `BLAM_TEST_HCEEK`, `BLAM_TEST_H2EK`, `BLAM_TEST_H3EK`, `BLAM_TEST_ODSTEK`, `BLAM_TEST_HREK`, `BLAM_TEST_H4EK` (`src/core/test_kits.rs:23-29`; `harness/kit.rs:26-39`) |
| What it loads | By `H2_SHOT_OBJECT` kind from a fixed table of 14 (`OBJECT_KINDS`, `shot.rs:281-296`: biped, scenery, machine, control, crate, giant, equipment, weapon, vehicle, effect_scenery, projectile, imposter, decorator_set, detail_object_collection); else `biped` with `H2_SHOT_BIPED`; else CE `gbxmodel`; else `.model` if the file exists, else `render_model` (`shot.rs:396-408`) |
| Options | `H2_SHOT_*` for variant, focus, scale, clip, weapon, hide, time, mode, light theme, grid, markers, imposter, camo, bloom, shadow, PRT, inputs, functions, force, vision, play/fire, drop (`shot.rs:26-48`, `:195-265`) |
| In-process API | `shoot(source, &[(Shot, ShotOptions)]) -> Vec<Shown>` with pixels, simulation dump, GL state, GL call log, feedback loops (`shot.rs:906-942`); `shot_frame` + `paint_shot` for tests that need the frame (`:392-606`, `:610-731`); `save_shot_png` (`:969-982`) |

**Can it shoot an sbsp or a scenario now? No.**

- No object kind for `scenario_structure_bsp` or `scenario`; an unknown kind
  panics (`ObjectKind::named`, `shot.rs:305-315`), and with no kind the tool
  loads a `.model` or `render_model` at the path (`:398-408`).
- `shot_frame` builds `PreviewLoadSettings { weapon, secondary_weapon,
  equippable, decorator_layout, ..Default::default() }` (`:411-417`), so
  `scenario_selection` is empty and a scenario would load no BSP
  (`load/scenario.rs:109`).
- The lower layers would work: `harness/kit.rs:104-133` `try_kit_preview_with`
  takes any extension and group and its settings; `build_frame` and `paint` are
  group-agnostic. `frame_cost`'s `BABOON_FRAME_COST_TAGS=game|path|extension`
  (`frame_cost.rs:87-103`) can already load an sbsp for CPU timing (not a
  scenario with ticks). Nothing does so today.
- Camera for a shot is yaw, pitch, `H2_SHOT_FOCUS`, `H2_SHOT_SCALE` about the
  bounds (`shot.rs:536-547`); there is no eye-position option.

## 11. Obstacles, ranked

Scale assumed: 1–3 M structure triangles, 500–3,000 placed objects, about 300
shaders, about 1,000 bitmaps. "Depth" is how far the change reaches in today's
code, not an estimate of effort.

| # | Obstacle | Where | Depth |
| --- | --- | --- | --- |
| 1 | **A preview is one merged mesh: one vertex buffer, one skeleton, no per-draw transform.** No pass has a model matrix (gen3 sets `Position_Compression_Scale` to identity; the shared prelude has only the camera). Objects could only be baked into the buffer, as held weapons are, which forfeits their animation, instancing of repeated scenery and per-object state | `data.rs:16-79`; `load/merge.rs:172-249`; `renderer/shaders/model.vert`; `gen3/pipeline/uniforms.rs:162-164` | Deepest. Needs a layer above `RenderModelPreview` (a list of drawables with transforms); the frame, slot, every game's batch loop and uniform binder take one preview today |
| 2 | **Per-object values by `u8` owner, linear finds and `String` maps.** 255 owners; one `FunctionValues` map built per object per frame; one bone palette; one variant / region map / animation | `data.rs:154`; `frame/mod.rs:228-291`; `frame/functions.rs:139-172`; `renderer/program.rs:14`; `state.rs:50-51,151` | Deep: the owner id is threaded through materials, every feature, effect onsets, the memo and each game's frame |
| 3 | **Lighting is one constant per frame.** One probe or light rig for everything; frame values have no per-draw input; lightmap, sun, per-object probe and per-cluster constants have nowhere to come from | section 3.4; `gen3/pipeline/uniforms.rs:123-124`; `dx9/passes/globals.rs`; `ce/shaders/base.rs:35-46` | Medium. Per-draw hooks exist (`Gen3PassHooks::draw_values`, `Dx9Binds::bind_own_batch`) |
| 4 | **No lightmapped entry exists in any game.** No world vertex compile, no lightmap UV or vertex colour stream, lit entries fixed to the object list, array samplers black, buffer samplers unbound; CE/H2 vertex stages are hand-written per name | section 4; `gen3/materials/prepare.rs:25`; `stages.rs:556-563`; `dx9/stage/` | Medium per game, five times over. The gen3 translator and `stages()` already take a vertex type and entry |
| 5 | **Structure geometry loses what a level draw needs.** CE and H2 come through JMS/ASS with no UVs and no shader references; gen3 drops lightmap UVs, vertex colour, cluster and instance identity and part sort points, and copies every instance's mesh | section 1.3 | CE/H2: a native decode that does not exist in Baboon. Gen3: moderate, the data is already in `RenderVertex` |
| 6 | **Textures: 8-bit RGBA only, CPU-decoded, 1,024 cap on 2D, per-slot pools, no budget.** No compressed upload, no float formats (HDR lightmaps, sky), CPU copies kept for the preview's life; the resolve is one serial worker with its own reader | section 5 | Medium: a second upload path beside `upload_image_linear`, and a cache above the slot |
| 7 | **Draw cost is batches × passes with a full uniform walk and a 257-node palette upload per draw; no culling of any kind; no state sorting.** Fine for about 300 structure batches; not for thousands of objects × parts × 3–5 passes | sections 3.5, 9.2, 9.4 | Medium: the inner loops of `draw_pass` and `bind_dx9_uniforms`, plus bounds per drawable |
| 8 | **Camera: orbit only, near and far tied to the bounds radius, 24-bit depth.** No eye position, no FOV; camera uniforms are decomposed (centre, scale, yaw, pitch) in the shared prelude and dx9 | section 7 | Medium, wide (about 20 files read the fields) but mechanical |
| 9 | **Shader translation is redone on every load; programs link at first draw.** About 300 shaders × several entries, serially, after the geometry load | section 4; `materials/resolve.rs:37-38` | Shallow–medium: the cache key exists; it needs a longer-lived owner |
| 10 | **Reload granularity.** Any setting or watched-file change reloads and re-uploads everything; two copies are alive meanwhile; BSP tags are read again (`load_once`); overlays clone the preview | section 1.2; `renderer/slot.rs:437-463` | Medium |
| 11 | **Whole-preview stand-ins used as geometry:** self-shadow box, shield sphere, camo sort point, skinned-batch sort point, particle ground, grid, CE point-light reach — all the preview's bounds or frame-wide flags | `dx9/shadow.rs:97-128`; `reach/shadow_pass.rs:38-58`; `stages.rs:43-46,144-181`; `renderer/slot.rs:796-798` | Shallow each, many sites |
| 12 | **Simulations are per slot and placed on the one skeleton;** fixed pools; one draw and upload per particle system and per antenna link | section 6; `renderer/slot.rs:141-154` | Medium |
| 13 | **Decorators draw only an opened set from a scattered patch,** always baked into the shared buffer as well | section 6 | Shallow–medium: `pack` already takes arbitrary placements, lights and blocks |
| 14 | **Slot eviction.** A level in a hidden tab gives its slot to the next preview shown; coming back re-uploads all of it | `renderer/slot.rs:95-110` | Shallow |
| 15 | **Inspect is a CPU ray cast** that re-places every vertex per view change and tests every triangle of each hit batch; a per-material BSP batch spans the level | `viewport/inspect.rs:62-169` | Medium |
| 16 | **UI and state assume one object:** the sidebar's cards, region picks by name, one animation player; nothing per tag is remembered between sessions | section 8 | Shallow–medium |
| 17 | **Limits that fail silently:** a merge past 65,535 materials returns without a note (`load/merge.rs:23-25`); the same shader in two BSPs or objects is two materials | `load/merge.rs:23-26,92-96` | Shallow |
| 18 | **No harness or gate reaches a level;** no GPU frame time is measured anywhere | sections 9.1, 10 | Shallow |
| 19 | **Water needs stages the translator lacks** (tessellation; H4's structured buffer) | `src/core/hlsl/emit.rs:17-21`; `h4/materials/shaders/mod.rs:283-306` | Deep, for that feature only |

### Reusable as it stands

| Piece | Where |
| --- | --- |
| The game table and hook traits: each game's object pass order, targets, bloom and composite | `renderer/game.rs`; `gen3/render.rs:78-293`; `dx9/pipeline.rs:17-80` |
| The translators, and `Gen3Sources::stages(definition, options, entry, vertex_type, …)` with `world` already in `VERTEX_TYPES`; the sweeps that push every entry × vertex type through translation and the driver | `src/core/hlsl`; `gen3/shaders/sources.rs:257-283`; `harness/sweeps.rs:75-130` |
| Material resolution for every object shader family, including CE `senv` on the model path, H2 templates, render methods, H4 materials, and the live single-material re-resolve | `materials/resolve.rs`; `load/live.rs` |
| `VertexStream`: parallel per-vertex streams with fixed attribute locations | `common/streams.rs:22-53` |
| The gen3 sbsp decode: UVs, tangents, materials, instance placement maths; `RenderVertex` already carries the lightmap UV and vertex colour | `load/derived/sbsp.rs:82-350` |
| HDR targets (`RGBA16F` accumulation, albedo/normal MRT), the depth copy, distortion, scene-behind copy, the snapshot | `gen3/pipeline/targets.rs`; `renderer/snapshot.rs` |
| Decorator instancing: records for three games, block compression, LOD choice, stipple cross-fade, wind, the per-game decorator shaders | `decorators/{instances,gpu,lod,stipple,wind,material}.rs` |
| Texture upload for 2D, cube and 3D with the bake's sampler and stored mips; `TexturePool`, `upload_distinct` | `gl/texture.rs`; `renderer/slot.rs:712-764`; `gl/upload.rs` |
| Transparent ordering with sort layers and sprites interleaved | `gen3/pipeline/sort.rs`; `stages.rs:1028-1148` |
| Feature readers that take an owner and a marker-to-place closure (`LoadCx`), and the feature-list machinery | `load/cx.rs`; `common/features.rs`; `common/attached.rs` |
| Load plumbing: workers with stale-reply checks, `ReadFiles` change tracking, notes, `TagReader::load_once` | `load/jobs.rs`; `load/reader.rs` |
| The headless GL harness, `shoot`, the pixel / GL-call gates, the CPU frame-cost harness, `try_kit_preview_with` | `harness/`; `gates/` |
| The egui overlays' projection through one camera type | `common/camera.rs:280-371` |

## 12. Not read, not determined

**Not read by anyone:** every `tests.rs` beyond the lines cited; `pose.rs`;
`campaign_evolved/`; `load/{detail,stand_in,imposter,variants,errors,overlays}.rs`
bodies; `gl/{chain,blit,occlusion,pass_state,scope,screen,query,current}.rs`;
`renderer/snapshot.rs` past its head; `viewport/{errors,pose_gizmo}.rs`;
`panel/` beyond `setup.rs`, `functions.rs:1-80`, `layout.rs:600-631`,
`viewport_size.rs:60-130`, `decorators.rs:15-31`; `gates/options.rs`; most of
`harness/sweeps.rs`; `harness/{gl,gl_win,links,gl_state}.rs`.

**Read by signature or in part only (sub-agents):** `ce/{effects,particle_systems,widgets}/`,
`ce/{contrails,antennas,flags,functions,weapons,markers}.rs`;
`h2/{contrails,light_volumes,liquid,particles,effect_part,function_exports}.rs`;
`src/core/shader_translate/ce.rs:140-700`, `h2.rs:150-296`; `src/core/hlsl/*`
(heads and error sites); `h3/leaves.rs` past 300; `gen3/{shield,sprites}.rs`;
`gen3/effects/*`; `reach/ik.rs`, `h4/ik.rs`; `h4/{flares,tracers,effects}/` bodies;
`particles/{movement,property,seeds}.rs`; `cloth/{links,wind}.rs`;
`animation/{blend_screens,ik}/`; `decorators/{halo2,halo_ce}/read.rs`.

**Not determined:**

- Any timing: load time of a BSP, translation, link or decode cost, frame time
  of a merged BSP. Nothing is recorded in the repo and nothing was run.
- Real counts for a level today (vertices, batches, materials after merging).
- Which gen3 render-method groups a BSP names (`rmtr`, `rmw `, `rmhg`, `rmd `,
  `rmfl`, …) resolve to a lit entry against a kit, and how they look under the
  object path. No shot of a BSP under Game Shaders was taken.
- Whether Reach's opaque materials also draw the shared shield-impact stage.
- H3's bloom surface formats (`gl/chain.rs` unread).
- Halo 2 Anniversary multiplayer: `Route::of` has no arm for it, so a gen3-tagged
  preview from that kit draws through the Halo 3 pipeline with
  `GameRules::DEFAULT` (`renderer/game.rs:172-182`, `load/games.rs:25-36`); what
  that draws was not examined.
- Anything on Windows.
