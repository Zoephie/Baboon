# 01 — Engine inventory for a scenario (level) preview

What `blam-tags` (`/Users/camden/Source/blam-tags/blam-tags`, branch `fix/audit-2026-12-engine`, head `2e45a3e`) reads for levels today, what it drops, and the per-game group and field map taken from `definitions/<game>/`.

**Evidence marks.** `[code]` read in the engine source at the cited line. `[json]` read from the definitions JSON by script. `[kit]` probed on a real kit tag with the prebuilt `blam-tag-shell get`. `[inferred]` not checked directly. Paths under `src/` are relative to `/Users/camden/Source/blam-tags/blam-tags/`.

**Field names** are the *clean* names a `field_path` takes (markup `& # : [ { * ! ^ |` and what follows cut off, `src/field_name.rs:59`). They are spelled exactly as the JSON spells them, typos included (`per-pxiel lightmap BSPs`, `chocalate mountain`, `structure lighting_info`, `runtime decal cound`, `sruntime tructure design zone flags`).

**Games.** H4 and H2A (`halo2amp_mcc`) came out identical on every block compared here except one `max_count`; "H4" below means both. ODST equals H3 unless a difference is listed.

---

## Part A — engine APIs

### A1. Scenario reading

There is **no typed scenario reader**. Everything is generic field access:

| API | Where | Notes |
|---|---|---|
| `TagStruct::field(name)`, `field_path("a/b[3]/c")`, `descend` | `src/api.rs:251`, `:322`, `:311` | Path grammar takes `[N]` and a `Type:name` filter per segment |
| Scalar readers `read_int_any`, `read_real`, `read_string`, `read_string_id`, `read_enum_name`, `read_flag_names`, `read_tag_ref_path`, `read_tag_ref_with_group`, `read_point3d`, `read_vec3`, `read_quat`, `read_euler3d`, `read_plane3d`, `read_rgb`, `read_real_bounds`, `read_block_index` | `src/api.rs:360`–`640` | Return `Option` or a zero default |
| `TagField::as_block / as_struct / as_array / as_data / as_resource / as_function` | `src/api.rs:804`–`913` | |
| `paths::tag_ref_path(&TagStruct, path) -> Option<String>`, `resolve_tag_path(root, rel, ext)`, `group_tag_to_extension(u32)` | `src/paths.rs:62`, `:79`, `:250` | Reference path to file path |

The only code that walks a scenario for level content is `extract::geometry::scenario_geometry` (`src/extract/geometry.rs:58`). It reads exactly two fields per BSP entry: `structure bsps[]/structure bsp` and `structure bsps[]/structure lighting_info` (`:88`–`:89`). It does not read the lightmap reference, skies, zone sets or any placement.

Nothing in the engine reads: placement blocks or palettes, `object names`, `skies`, `zone sets`, scenario `decorators`, `decals`, `light volumes`, `cubemaps`, atmosphere / weather / camera-fx palettes, `scenario cluster data`, child scenarios or scenario resource tags. `[code: grep over src/ outside iostore and convert]`

Nearby helpers that touch scenarios without being readers: `element_label` (block element labels), `index_targets`, `convert` (H2→H3 scenario conversion), `_meta.json`'s `placement_palettes` map (placement block → palette block name, six games, absent for CE) `[json]`.

Baboon already has an sbsp preview loader that calls these engine functions (`src/app/model_preview/load/derived/sbsp.rs:28`), and its doc comment mentions a "scenario composite". That is app-side and not mapped here.

### A2. Structure BSP reading

#### H3 / ODST / Reach / H4 — native decode exists

```rust
// src/render_model.rs:2671
pub fn extract_sbsp_render_geometry_meshes<F>(root: &TagStruct<'_>, bounds_for: F)
    -> Result<Vec<RenderMesh>, RenderModelError>
where F: Fn(usize) -> CompressionBounds;
```

It returns one `RenderMesh` per `render geometry/meshes[i]`, in tag order, with indices forced to triangle lists (`IndexFormatPolicy::ForceTriangleList`, `:2629`; the schema's `index buffer type` lies for sbsp). The caller supplies compression bounds per mesh. The rule the ASS path and Baboon both use: a cluster mesh takes identity, an instanced-geometry mesh takes `compression info[def."compression index"]` (`src/ass.rs:450`, `:540`).

| Type | Line | Carries |
|---|---|---|
| `RenderMesh` | `:753` | `vertices`, `indices: Vec<u32>` (raw order kept for list meshes), `parts`, `subparts`, `rigid_node_index`, `use_region_index_for_sorting` |
| `RenderVertex` | `:803` | `position`, `texcoord` (unflipped), `normal`, `tangent`, `binormal`, `node_indices[4]`, `node_weights[4]`, `lightmap_texcoord`, `vert_color` |
| `RenderMeshPart` | `:829` | `material_index` (into sbsp `materials`), `index_start`, `index_count`, `part_type: GeometryPartType`, `sort_position: Option<SortingPosition>` |
| `GeometryPartType` | `:131` | opaque not drawn / shadow only / shadow casting / non shadowing / transparent / lightmap only |

Related entry points: `extract_render_geometry_meshes(root)` (`:2640`), `extract_render_geometry_meshes_at(root, geometry_path)` (`:2661`, any `global_render_geometry_struct` such as `imported geometry`, `decorator instance buffer`, `preplaced decal geometry`; it applies `compression info[0]` to every mesh), `RenderModel::read_raw_geometry(tag) -> Geometry` (`:906`, schema-faithful tree, reads the root `render geometry` only), `extract_decorator_subparts(tag)` (`:2951`, for a decorator's `render_model`).

**What the derived layer drops** `[code: read_meshes_at_path :2692, decode_render_vertex :3035]`:

- `part flags` (`is water surface`, `per vertex lightmap part`, transparency and cull-distance bits; enum at `:89`). Only `part type` survives.
- Mesh-level `mesh flags` except the one sorting bit; `vertex type`; `PRT vertex type`; Reach/H4 `lighting policy`.
- `raw water data` (`raw water indices`, `raw water vertices`: `local info`, `water velocity`, `base texcoord`) and `water indices start`. These are read only by the raw tree (`:2449`, `RawWaterAppend` `:678`).
- `per_mesh_prt_data` (`mesh pca data`), raw tree only (`:2505`).
- `per_instance_lightmap_texcoords` on the sbsp, raw tree only (`:2522`).
- H4 `texcoord1` (second UV set), read nowhere.
- Reach/H4 `raw imposter data`, `raw instance imposter verts`, `raw blendshapes`, `per vertex lighting vertex size`, read nowhere.
- `per mesh subpart visibility`, `user data`, `instance buckets` (the last in the raw tree only).

**Vertex types.** `MeshVertexType` (`:210`) names every schema option of every game (world, rigid, skinned, flat world, decorator, water, patchy_fog, tessellated, imposter, blendshape, …). For kit tags the type does not select a decoder: every vertex is read from the author-format `raw vertices` block, whose struct has the same fields whatever the type (`position, texcoord, normal, binormal, tangent, lightmap texcoord, node indices[4], node weights[4], vertex color`, plus `texcoord1` on H4) `[json]`. The type only gates decompression (`CompressionBounds::for_vertex_type`, `src/geometry.rs:201`: rigid/skinned families decompress, world/flat world never). GPU buffer decoding (`render_geometry::decode_vertex_buffer`, `src/render_geometry/decode.rs:129`) covers `rigid compressed`, `skinned compressed`, `rigid`, `skinned`, `world`, `decorator`, `position only`, and is used only for Xbox 360 monolithic builds. It does not decode static-per-pixel, static-per-vertex, vertex-colour, PRT, water or tessellated streams.

**Indices.** `raw indices` (16-bit) or `raw indices32` (Reach/H4), merged to `Vec<u32>` (`geometry::read_mesh_indices`, `src/geometry.rs:416`, crate-private). Part `index start` / `index count` are `i16` on H3/ODST and wrap; the reader sums subpart ranges instead (`:2823`–`:2877`).

**Compression bounds.** `geometry::CompressionBounds` (`src/geometry.rs:153`), `read_compression_bounds_at(root, index)` (`:269`), `read_compression_bounds_at_path(root, path, index)` (`:275`), `for_mesh` (`:219`).

**Not read natively on any gen3 game** (present in ASS export where marked): clusters beyond `mesh index` (bounds, sky / atmosphere / camera-fx / weather indices, `portals`, `decorator groups`, `cluster cubemaps`), `cluster portals` (ASS), PVS (`pvs bound object *`, H4 `Optional PVS data`), `markers` (ASS), `environment objects` + palette (ASS, as xrefs), `detail objects`, `decorator sets` / `decorator instance buffer`, `runtime decals`, Reach/H4 `preplaced decal*`, `marker light palette`, `cheap light references`, `widget references`, `sky owner cluster`, `transparent planes`, `instance imposters`, H4 `external references` (prefabs) and `emissive materials`.

#### Halo 2 — no native sbsp decode

Only `AssFile::from_scenario_structure_bsp_h2(tag) -> Result<AssFile, AssError>` (`src/ass.rs:690`). Geometry comes from `clusters[i]/cluster data[0]/section` and `instanced geometries definitions[i]/render info/render data[0]/section` through `build_h2_section_object` (`:1714`). The H2 `render_model` path has a section decoder that yields `RenderMesh` (`read_h2_section`, `src/render_model.rs:1621`), but it is private and reads `section data[0]/section`, not the sbsp paths.

The H2 `raw vertices` struct holds `position, node indices (OLD)[4], node weights[4], node indices (NEW)[4], use new node indices, adjusted compound node index, texcoord, normal, binormal, tangent, anisotropic binormal, secondary texcoord, primary lightmap color, primary lightmap texcoord, primary lightmap incident direction` `[json]`. The ASS path keeps `position`, `normal`, `texcoord`.

#### Halo CE — no native sbsp decode

Only `JmsFile::from_scenario_structure_bsp_ce(tag)` (`src/jms/render.rs:866`) and `JmsFile::from_scenario_structure_bsp_ce_collision(tag)` (`src/jms/collision.rs:278`). The render path reads `lightmaps[i]/materials[j]`: `vertex buffers[0]/count`, the `uncompressed vertices` blob at stride 56 (position, normal, binormal, tangent, uv; little-endian floats inside a big-endian tag), the `surfaces` / `surface count` range into root `surfaces[]/vertices[3]`, and `shader`.

#### What the text scenes keep and drop

| | CE JMS (`jms/render.rs:866`) | H2 ASS (`ass.rs:690`) | H3+ ASS (`ass.rs:394`) |
|---|---|---|---|
| Position | ×100 (cm) | ×100 | ×100, decompressed |
| Normal | kept | kept | kept |
| Tangent / binormal | kept | **dropped** (`AssVertex` has none, `:101`) | **dropped** |
| UV0 | kept, V flipped (`1 − v`) | kept, V flipped | kept, V flipped (`:1683`) |
| Lightmap UV | **dropped** (the 20-byte lightmap vertices after the rendered ones are skipped, `:901`–`:907`) | **dropped** | **dropped** |
| Second UV, vertex colour, lightmap colour / incident direction | n/a | **dropped** | **dropped** (`color` written as default) |
| Shader | basename only | basename of `shader`, else `old shader` (`:1693`) | `ShaderResolver::ass_name` (basename, or `<collection> <name>`) plus `BM_LMRES` (`:1466`) |
| Lightmap index / per-material lighting | **dropped** (`lightmaps[i]/bitmap`, `ambient color`, `distant light *`, `shadow *`, `reflection tint`) | n/a | n/a |
| Cluster structure | flattened into one mesh | one object per cluster | one object per cluster |
| Part type, part flags, sort positions | n/a | **dropped** | **dropped** |
| Instanced geometry | n/a | definitions deduped by content, one instance per placement (`forward/left/up/position/scale`) | same (`:483`–`:602`) |
| Portals, weather polyhedra, markers, environment objects, collision BSP | **dropped** (collision is a separate JMS) | kept (`push_portals :2200`, `push_weather_polyhedra :1798`, `push_markers :1845`, `push_environment_objects :1875`) | kept; plus stli lights via `add_lights_from_stli` (`:1326`) |
| Water, decorators, detail objects, runtime decals, lens flare markers, fog planes, mirrors | **dropped** | **dropped** | **dropped** |

`push_environment_objects` looks up `environment objects`; H4 renamed the block `(DEPRECATED) environment objects` and moved the data to `structure_meta`, so H4 gets none `[inferred from names]`.

### A3. Lightmaps

| Game | Engine support |
|---|---|
| CE | None. `lightmap bitmaps`, `lightmaps[i]/bitmap` and the lightmap vertex stream are never read. |
| H2 | None. `scenario_structure_lightmap` appears only in the group-name table. |
| H3+ | `extract_per_instance_lightmap_uvs(root) -> Vec<PerInstanceLightmapUvs>` (`src/render_model.rs:3008`) walks an `Lbsp` tag's `imported geometry/per_instance_lightmap_texcoords[i]/texture coordinates[k]/lightmap texcoord`. It has no caller in the engine or in Baboon `[code: grep]`. `RenderVertex::lightmap_texcoord` is filled for whatever geometry is decoded; `extract_render_geometry_meshes_at(root, "imported geometry")` would decode the Lbsp's own mesh copy. |

Not read anywhere: `scenario_lightmap` (BSP reference lists, airprobes, scenery probes, machine probes), Lbsp `clusters[]` / `instances[]` (texture array index, per-vertex block index), `bsp per-vertex data`, `probes`, `compression vectors`, the lightprobe / intensity texture references, H4's hybrid vMF texture set, `scenario_structure_lighting_info` beyond the ASS light export.

`src/extract/` touches lightmaps nowhere. The converter knows `Lbsp` has three geometry structs (`imported geometry`, `shadow geometry`, `Dynamic Light Shadow Geometry`; `src/render_geometry/hydrate.rs:101`).

### A4. Bitmaps

```rust
Bitmap::new(tag: &TagFile) -> Result<Bitmap, BitmapError>          // src/bitmap/mod.rs:236
Bitmap::image(index) -> Option<BitmapImage>                         // :313
BitmapImage::{width, height, depth, mipmap_levels, format, texture_type, curve,
              is_cube, is_array, is_volume, layer_count, subresource_order}   // :1176–:1282
BitmapImage::pixel_bytes() -> Result<&[u8], _>                      // :1297  whole chain, all layers
BitmapImage::cube_face_bytes(face) / cube_face_level_bytes(level, face)       // :1317 / :1325
BitmapImage::volume_slice_bytes(slice) / volume_level_bytes(level, slice)     // :1351 / :1362
bitmap::subresource_offset(format, w, h, levels, layers, order, layer, level) // :1142
bitmap::decode::decode_to_rgba8(format, w, h, input, p8_palette) -> Vec<u8>   // src/bitmap/decode.rs:37
BitmapFormat::{level_bytes, surface_bytes, is_compressed, is_signed, is_default_srgb} // src/bitmap/format.rs
BitmapDefinition::from_tag(tag)   // :578  sequences, sprites, usage overrides
```

- **Formats** (`BitmapFormat`, `src/bitmap/format.rs:41`, resolved by option name `:230`): a8, y8, ay8, a8y8, r8, r5g6b5, a1r5g5b5, a4r4g4b4 (+font), x8r8g8b8, a8r8g8b8, dxt1/3/5, dxt5nm, dxt3a / dxt5a families (mono, alpha, 1111), dxn (unsigned on 360; `DxnSnorm` on PC, chosen at `mod.rs:1213`), dxn_mono_alpha, ctx1, dxt5_red/green/blue, v8u8, g8b8, q8w8v8u8, v16u16, a2r10g10b10, a16b16g16r16, signedr16g16b16a16, l16, r16g16, 16f_mono, 16f_red, abgrfp16, abgrfp32, p8 / p8-bump (CE and H2 palettes), bc7 (CE MCC only).
- **Not decoded:** `software rgbfp32`, `depth 24`, the `unused*` slots, and H2's `argbfp32` / `rgbfp32` / `rgbfp16` (no variant). There is no BC6H `BitmapFormat`; `decode_bc6h` (`decode.rs:550`) is crate-private and serves the Unreal path.
- **HDR.** `decode_to_rgba8` clamps float formats to 0..1 and returns 8-bit (`decode.rs:23`). There is no float decode output. A renderer wanting HDR must upload the raw bytes from `pixel_bytes()`.
- **Signed formats** are biased +128 (or +32768) on decode; `is_signed` reports them.
- **Texture types** (`BitmapType`, `format.rs:529`): 2D, 3D, cube map, array. Cube maps are stored level-major with faces in the game's order (`CUBE_FACE_SLOTS`, `mod.rs:1102`); arrays and 2D are chain-major (`SubresourceOrder`, `:1117`). 3D is readable per slice on PC; refused on Xbox 360; refused by the DDS/TIFF writers.
- **Mips:** `mipmap_levels()` is `mipmap count + 1`. Sizes are computed from format and dimensions, not from `pixels size`, which is stale on some MCC tags (`:1284`).
- **sRGB:** `BitmapImage::curve()` plus `BitmapFormat::is_default_srgb()` (`format.rs:198`).
- **Lightmap bitmaps:** no special handling. What the kits hold `[kit]`:

| Game | Lightmap bitmap observed |
|---|---|
| CE `levels\a10\a10a.bitmap` | 30 images, 2D, `r5g6b5`, 256×256, no mips, `usage` = light map; colour plate present |
| H2 `03a_oldmombasa_earthcity_1_lightmap_bitmaps.bitmap` | 541 images, 2D, `a8r8g8b8` (image 0 is 32×32; the `_truecolor_` tag's image 0 is 256 wide); 85 MB of pixels in one tag |
| H3 `020_base_lightmap_020_bsp_000_16f_lp_array_dxt5.bitmap` | 1 image, **array**, `dxt5`, 1024×1024×8 layers, linear curve; the `_intensity_` twin is 2 layers |
| H4 `ca_dropoff_…_hybrid_pixel_intensity_dxt5.bitmap` | array, `dxt5`, 1536×1536×2; per-vertex data is an `r5g6b5` array 1024×156×5 |

The arrays decode per layer through `pixel_bytes()` and `subresource_offset`. How SH coefficients or vMF lobes are packed across layers is not in the engine.

### A5. Where kit data lives and how the engine resolves it

`tag_resource` fields exist as `TagResource` (`src/api.rs:1274`) with `kind()` Null / Exploded / Xsync (`:1456`), `as_struct()` (`:1323`) and `exploded_payload()` (`:1345`). In MCC kit tags every level resource probed is **null**; the data is in ordinary inline blocks and `data` fields `[kit]`. There are no external resource files for any of the six kits.

| Game | Structure geometry | Indices | Bitmap pixels |
|---|---|---|---|
| CE | `lightmaps[]/materials[]/uncompressed vertices` (data; 76 bytes per vertex = 56 rendered + 20 lightmap, 2012 × 76 = 152,912 confirmed) and `compressed vertices` (data) | root `surfaces[]/vertices[3]` | root `processed pixel data`, `bitmaps[]/pixels offset` |
| H2 | `clusters[]/cluster data[0]/section/raw vertices` (block); `vertex buffers` empty | `…/section/strip indices[]/index` (i16, lists despite the name) | `processed pixel data` |
| H3, ODST | `render geometry/per mesh temporary[]/raw vertices` (block); `render geometry/api resource` null | `…/raw indices[]` (u16) | `processed pixel data`; `hardware textures` empty |
| Reach, H4 | same | `raw indices` or `raw indices32` | same |

Other inline level data `[kit]`: instanced-geometry definitions and the collision BSP at `resource interface/raw_resources[0]/raw_items/…` (H3+), with `resource interface/tag_resources` and `cache_file_resources` null; H2 keeps them at root.

Xbox 360 monolithic builds differ: `MonolithicCache::read_tag` (`src/monolithic/cache.rs:216`) hydrates `tgxc` resources and rebuilds `per mesh temporary` from GPU buffers (`render_geometry::hydrate`, `hydrate.rs:124`), so the same readers work.

### A6. Sky, atmosphere, fog, weather, camera fx, wind, water, decal, light, lens flare, cubemap

**No typed reader for any of them.** The only level-lighting fragments:

- `RenderModel::sky_lights: Vec<SkyLight>` (`direction`, `intensity`, `solid_angle`; `src/render_model.rs:707`, read at `:2550`) from a sky's `render_model`; also `default_lightprobe` and `volume_samples`.
- `AssFile::add_lights_from_stli` (`src/ass.rs:1326`) reads `stli` `generic light definitions` / `generic light instances` / `material info` into ASS text records.
- `render_method` / `material` modules bake shader parameters for any render method, `shader_water` and `shader_decal` included, with nothing level-specific.
- `tag_function` evaluates the function blobs these tags use.

The group names are known only to `paths::group_tag_to_extension` (`src/paths.rs:250`).

### A7. Geometry extraction to ASS / JMS

```rust
// src/extract/mod.rs:88
pub trait TagResolver {
    fn resolve(&self, reference: &str, group_ext: &str, group_tag: u32) -> Result<TagFile, ExtractError>;
    fn shaders(&self) -> &dyn ShaderResolver { &NoShaders }
}
// src/extract/geometry.rs:44, :58, :230
pub fn scenario_geometry_to_dir(scenario, resolver, out_dir, scenario_stem) -> Result<GeomSummary, ExtractError>;
pub fn scenario_geometry(scenario, resolver, out_root, scenario_stem, flat) -> Result<GeomSummary, ExtractError>;
pub fn emit_ce_bsp_jms(tag, out_root, stem, flat) -> Result<Vec<(PathBuf, String)>, ExtractError>;
```

Per BSP: CE writes a render JMS and a collision JMS; H2 an ASS v2; H3+ an ASS v7 plus stli lights. `TagResolver` is the one existing abstraction for "resolve a reference to a parsed tag" and is reusable by a level loader.

Field paths the builders use, all reusable `[code]`:

- H3+: `clusters[]/mesh index`; `render geometry/{meshes, per mesh temporary, compression info}`; `meshes[]/{parts, subparts}`; `parts[]/{render method index, subpart start, subpart count, index start, index count}`; `resource interface/raw_resources[0]/raw_items/instanced geometries definitions[]/{mesh index, compression index, collision info}`; `instanced geometry instances[]/{instance definition, scale, forward, left, up, position, name}`; `materials[]/{render method, properties[]/{type, real-value}}`; `cluster portals[]/vertices`; `weather polyhedra[]/planes[]/plane`; `markers[]/{name | marker parameter, rotation, position}`; `environment object palette[]/definition`; `environment objects[]/{palette_index, translation, rotation, scale, name}`.
- H2: `clusters[]/cluster data[0]/section/{raw vertices, strip indices, parts}`; `parts[]/{material, strip start index, strip length}`; `instanced geometries definitions[]/render info/render data[0]/section`; `materials[]/{shader, old shader}`; root `collision bsp`.
- The inverse, `sbsp_import::structure_bsp_from_ass` (`src/sbsp_import.rs:304`), documents which of the 56 top-level sbsp blocks it writes and lists lightmap data, pathfinding and the fx palettes as not written (`:570`–`:585`).

### A8. Loading API and cost

| API | Where | Notes |
|---|---|---|
| `TagFile::read(path)` | `src/file.rs:322` | MCC chunked tags (H3+). Reads the whole file into memory, then parses |
| `TagFile::read_from_bytes(&[u8])` | `:424` | |
| `TagFile::read_dependency_references(path) -> Option<Vec<(u32, String)>>` | `:331` | Reads only the `want` stream: cheap dependency closure for H3+; `None` for classic tags |
| `classic::read_classic_tag_file(bytes, layout)` | `src/classic.rs:595` | CE (big-endian body) and H2. Needs a `TagLayout` built from the group's JSON (`TagLayout::from_json` `src/schema.rs:322`, shared form `:358`) |
| `MonolithicCache::open / find_tag / read_tag` | `src/monolithic/cache.rs:83`, `:162`, `:216` | H4 Xbox 360 development builds; read-only |
| `Game::of(tag)`, `GameId` | `src/game.rs:200`, `:43` | The engine has its own `GameId` |
| `TagFile::heap_size() -> TagHeapSize` | `src/heap_size.rs` | Heap estimate split into data / layouts |

The parsed model keeps each block's elements as one contiguous `raw_data` buffer and decodes values on access (`src/data.rs:1429`). There is no lazy or partial parse and no memory mapping: opening an sbsp materialises all of it.

**Recorded numbers** (`docs/performance-review.md:29`–`37`): H3 `TagFile::read` over 15,554 tags ≈ 1.1 s; H2 classic read over 28,177 tags 3.06 s; CE classic read over 11,539 tags 0.58 s; building all 1,492 layouts 0.66 s, then cached per process; field lookup by name ≈ 23 ns; `Bitmap::new` over 3,210 H3 bitmaps 6.8 ms. No sbsp-specific number is recorded on this branch. The `object-simulator` commit `becd803` records "Ten Halo 3 BSPs decode in 1.4 s instead of 16.4 s (a plain walk of their values takes 0.9 s)".

**Measured for this report.** `/usr/bin/time -l blam-tag-shell get <tag> clusters`, release binary of Dec 5. Wall time covers process start, file read, full parse and one lookup. Peak RSS is the whole shell process, not `heap_size()`.

| Tag | File | Wall | Peak RSS |
|---|---:|---:|---:|
| CE `a10g` sbsp | 15 MiB | 0.06 s | 101 MiB |
| H2 `earthcity_cine_intro_bsp` sbsp | 33 MiB | 0.32 s | 281 MiB |
| H3 `020_bsp_000` sbsp | 17 MiB | 0.16 s | 194 MiB |
| H3 `s3d_edge` sbsp (largest in kit) | 161 MiB | 0.41–0.61 s | 1.79 GiB |
| ODST `h100_030` sbsp | 87 MiB | 2.48 s (one run, probably cold) | 766 MiB |
| Reach `condemned` sbsp (largest in kit) | 183 MiB | 0.80 s warm | 2.53 GiB |
| H4 `ca_dropoff_bsp01` sbsp | 129 MiB | 0.36 s warm | 1.26 GiB |
| H3 `020_base.scenario` | 8.7 MiB | 0.04 s | 63 MiB |

Two cautions. First runs were far slower (Reach 10.4 s, H4 2.85 s) while other probes ran beside them, so cold-cache and contended costs are much higher than the warm figures. Peak RSS ran at roughly 7–14× file size; a ten-BSP campaign level held parsed at once would not fit in memory at that ratio, so a loader has to decode and drop each tag.

Decode cost on top of parse is not measured. `decode_render_vertex` does about nine by-name field lookups plus two array walks per vertex (`src/render_model.rs:3035`) through the generic API, so the per-vertex cost is far above a typed copy `[inferred]`.

### A9. The `object-simulator` branch (not checked out; 14 commits over merge-base `2c2e5d4`, head `2fb7b1b`, 2026-11-29)

From `git log master..object-simulator` and `git show --stat`:

1. `blam-tags-model`: every MCC game's definitions loaded into one typed, merged model. Structs joined across games by guid (classic games by field path), fields by name or old name, option lists merged with a per-game value map.
2. `blam-tags-definitions`: a build script generates Rust types for every group of every game (3,521 types, 1,818 enums), laid out after Bungie's source files, enums as `TagEnum<E, S>` / `TagFlags<E, S>`.
3. `blam-tags-derive`: the attribute macros that bind each field, option and flag by name per game.
4. `blam-tags-defgen`: aligns Ares (H3) and reach-tool_faux (Reach) headers to the model and writes `names.json` (Bungie member names).
5. Runtime decode `decode_group` reads any tag through its group's type; the gate decodes every kit tag of every group; old H2 struct versions upgrade as tool does.
6. Binder (`becd803`): each layout struct is bound once and reused for every instance (`TagStruct::layout_key` / `field_by_index`), which is the 16.4 s → 1.4 s figure for ten H3 BSPs.
7. Postprocess registry: per-group ported tool procs run after decode (H3 / ODST and CE weapons so far), reporting which games have none.
8. Cross-game port: `decode_port` plus an encoder; object-family tags round-trip in every kit and port H3↔Reach, Reach→H4, H2→H3.
9. `blam-sim`: crate skeleton mirroring Ares' directories, with `tag_files::TagCache` (reads a kit's tags by reference, decodes once, keeps them) and a generated object hierarchy (`ObjectTag`, `UnitTag`, `object_of()`).
10. Units as types for real fields (1,668 fields).

**What it would give a level loader that this branch lacks:** generated typed structs for `scenario`, `scenario_structure_bsp`, the lightmap groups and every placed object across all seven games, with cross-game field unification done once in the model instead of per-reader name fallbacks; a decode fast enough for whole BSPs; a typed tag cache keyed by reference; and a place to run tool's postprocess, which loose tags lack. It contains no renderer-facing geometry or lightmap code, and its postprocess ports cover weapons only.

---

## Part B — group map and field paths `[json unless marked]`

### B1. Groups per game (name `4CC`)

All seven games: `scenario` `scnr`, `scenario_structure_bsp` `sbsp`, `bitmap` `bitm`, `wind` `wind`, `lens_flare` `lens`, `light` `ligh`, `detail_object_collection` `dobc`.

| Role | CE | H2 | H3 / ODST | Reach | H4 / H2A |
|---|---|---|---|---|---|
| Lightmap | none (bitmap ref on sbsp) | `scenario_structure_lightmap` `ltmp` | `scenario_lightmap` `sLdT`, `scenario_lightmap_bsp_data` `Lbsp` | `sLdT`, `Lbsp`, `lightmapper_globals` `LMgS`, `scenario_wetness_bsp_data` `wetn` | `sLdT`, `Lbsp`, `LMgS`, `lightmap_model_globals` `LMMg`, `render_model_lightmap_atlas` `rmla`, `authored_light_probe` `aulp`, `wetn` |
| Lighting variables | — | `chocolate_mountain` `gldf` | `chocolate_mountain_new` `chmt` | `chmt` | — |
| Structure lighting info | — | (`scenario_structure_lighting_resource` `sslt`) | `scenario_structure_lighting_info` `stli` (+ `sslt`) | `stli` (+ `sslt`) | `stli` |
| Structure design / seams / meta | — | — | `structure_design` `sddt`, `structure_seams` `stse` | `sddt`, `stse` | `sddt`, `stse`, `structure_meta` `smet` |
| Sky | `sky` `sky ` | `sky` `sky ` | no sky group: `skies[]/sky` refers to `scenery` `scen` | same | same |
| Atmosphere | in `sky` | in `sky` + scenario palettes | `sky_atm_parameters` `skya` | `skya` (field `old atmosphere`), `atmosphere_fog` `fogg`, `atmosphere_globals` `atgf` | `fogg`, `atgf` |
| Fog | `fog` `fog ` | `planar_fog` `fog `, `patchy_fog` `fpch` | `planar_fog` `fog `, `patchy_fog` `fpch` | `planar_fog_parameters` `pfpt` | `pfpt` |
| Weather / rain | `weather_particle_system` `rain` | `weather_system` `weat` | none (a `Weather effect` `effe` ref inside `skya`) | `rain_definition` `rain`, `weather_globals` `wxcg` | `rain`, `wxcg` |
| Camera fx / post | — | `screen_effect` `egor` | `camera_fx_settings` `cfxs`, `area_screen_effect` `sefc`, `screen_effect` `egor`; ODST adds `vision_mode` `vmdx` | `cfxs`, `sefc`, `ssao_definition` `ssao`, `vmdx` | `cfxs`, `sefc`, `ssao`, `vmdx` |
| Cubemaps | — | `sky/cubemap` block only | `scenario_cubemap_resource` `cub*`; pixels in a per-BSP `bitm` | same | per-BSP `bitm` only |
| Decorators | `dobc` | `decorator_set` `DECR`, `decorators` `DECP`, `dobc` | `decorator_set` `dctr`, `scenario_decorators_resource` `dc*s`, `dobc` | same | `dctr`, `dobc` |
| Decals | `decal` `deca` | `decal` `deca` | `decal_system` `decs` | `decs` | `decs` |
| Water | `shader_transparent_water` `swat` | sbsp `water definitions` + `shader` `shad` | `shader_water` `rmw `, `render_water_ripple` `rwrd` | + `water_physics_drag_properties` `wpdp` | + `shader_waterfall` `rmwf` |
| Light volumes, glows | `light_volume` `mgs2`, `glow` `glw!`, `lightning` `elec` | `light_volume` `MGS2` | `light_volume_system` `ltvl`, `new_cinematic_lighting` `nclt` | + `cheap_light` `gldf`, `lightning_system` `ZZAP` | + `light_cone` `licn`, `light_rig` `lrig` |
| Imposters / perf | — | — | `performance_throttles` `perf` | `instance_imposter_definition` `iimz`, `imposter_model` `impo`, `perf` | same, plus `streamingzoneset` `SDzs`, `prefab` `prfb` |

`gldf` is `chocolate_mountain` in H2 and `cheap_light` in Reach / H4: same 4CC, different group.

**Object groups** (from each group's `parent_tag`): `object` `obje` → `scenery` `scen`, `sound_scenery` `ssce`, `projectile` `proj`, `unit` `unit` {`biped` `bipd`, `vehicle` `vehi`, `giant` `gint` (H3+)}, `item` `item` {`weapon` `weap`, `equipment` `eqip`, `garbage` `garb` (CE, H2)}, `device` `devi` {`device_machine` `mach`, `device_control` `ctrl`, `device_light_fixture` `lifi` (CE, H2), `device_terminal` `term` (H3+), `device_arg_device` `argd` (ODST), `device_dispenser` `dspn` (H4)}, `crate` `bloc` (H2+), `creature` `crea` (H2+), `effect_scenery` `efsc` (H3+), `placeholder` `plac` (CE), `entity` `ents` {`spawner` `spnr`} (H4). `light` is not an object group; scenario `light volumes` place `ligh` tags directly.

### B2. Scenario (`scnr`) top-level fields

#### BSP list and per-BSP references — `structure bsps[]`

| Game | Fields that matter |
|---|---|
| CE | `structure bsp` (`sbsp`). The lightmap is on the sbsp. |
| H2 | `structure bsp`, `structure lightmap` (`ltmp`), `flags`, `default sky` |
| H3, ODST | `structure bsp`, `structure design` (`sddt`), `structure lighting_info` (`stli`), `size class`, `flags`, `default sky`, `default instance fade start pixels`, `default instance fade end pixels`, `cubemap bitmap group reference` (`bitm`), `wind` (`wind`), `cloned bsp flags` |
| Reach | as H3 minus `structure design`; plus `local structure bsp`, `local structure lighting_info`, `lightmap setting` (struct), `custom gravity scale`. Designs move to root `structure designs[]/{structure design, local structure design}` |
| H4 | `structure bsp`, `local structure bsp`, `structure metadata` (`smet`), `size class`, `refinement size class`, `flags`, `default sky`, `bsp specific cubemap` (`bitm`), `wind`, `authored light probe`, `vehicle authored light probe` (`aulp`), `max shadow count scale`, `decorator sunlight minimum`, `volumetric light shaft settings`, `floating shadow settings`, `cloned bsp flags`, `lightmap setting`, `custom gravity scale`. `stli` moves onto the sbsp (`structure lighting_info`) |

Lightmap root reference, H3+: **`new lightmaps`** (`sLdT`). H3 / ODST / Reach also carry `chocalate mountain` (`chmt`); H3 / ODST a `chocalate mountains[]/chocalate mountain` block and `zone sets[]/chocalate mountain override`. H2: `structure bsp lighting[]/{bsp, lighting points[]/position}` and `global lighting` (`gldf`).

#### Sky — `skies[]`

| Game | Fields |
|---|---|
| CE, H2 | `sky` (`sky `) |
| H3, ODST | `sky` (`scen`), `name` (index into `object names`), `active on bsps` |
| Reach, H4 | plus `cloud scale`, `cloud speed`, `cloud direction`, `cloud texture` (`bitm`) |

Which sky a cluster shows: CE sbsp `clusters[]/sky`; H2 / H3 / ODST / Reach sbsp `clusters[]/scenario sky index` (H2 adds `scenario visible sky index`); `structure bsps[]/default sky`; sbsp `sky owner cluster[]/cluster owner`. H4 clusters have no sky index (`skies[]/active on bsps`, `zone sets[]/sky clear color`).

#### Zone sets (H3+)

`zone sets[]`: `name`, `pvs index`, `flags`, `bsp zone flags`, `required designer zones`, `forbidden designer zones` (not H4), `cinematic zones`, `hint previous zone set`, `audibility index`. Reach / H4 add `name string`, `structure design zone flags`, `runtime bsp zone flags`, `sruntime tructure design zone flags`, `planar fog visibility[]/structure visiblity`; H4 adds `streaming_reference_tag` (`SDzs`), `world bounds min`, `world bounds max`, `sky clear color`. Also `zone set pvs`, `lighting zone sets[]/{name, rendered bsp flags, extra bsp flags}`, `designer zones`. CE and H2 have no zone sets: `bsp switch trigger volumes`, and H2 `bsp transition volumes`.

#### Placement blocks and palettes

Every palette entry's reference field is `name`, except `neuticle palette[]/definition`.

| Placement block → palette | Group | CE | H2 | H3 | ODST | Reach | H4 |
|---|---|:-:|:-:|:-:|:-:|:-:|:-:|
| `scenery` → `scenery palette` | `scen` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `bipeds` → `biped palette` | `bipd` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `vehicles` → `vehicle palette` | `vehi` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `equipment` → `equipment palette` | `eqip` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `weapons` → `weapon palette` | `weap` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `machines` → `machine palette` | `mach` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `controls` → `control palette` | `ctrl` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `light fixtures` → `light fixtures palette` | `lifi` | ✓ | ✓ | | | | |
| `sound scenery` → `sound scenery palette` | `ssce` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `light volumes` → `light volumes palette` | `ligh` | | ✓ | ✓ | ✓ | ✓ | |
| `crates` → `crate palette` | `bloc` | | ✓ | ✓ | ✓ | ✓ | ✓ |
| `creatures` → `creature palette` | `crea` | | ✓ | ✓ | ✓ | ✓ | ✓ |
| `terminals` → `terminal palette` | `term` | | | ✓ | ✓ | ✓ | ✓ |
| `giants` → `giant palette` | `gint` | | | ✓ | ✓ | ✓ | ✓ |
| `effect scenery` → `effect scenery palette` | `efsc` | | | ✓ | ✓ | ✓ | ✓ |
| `arg devices` → `arg device palette` | `argd` | | | | ✓ | | |
| `dispensers` → `dispenser palette` | `dspn` | | | | | | ✓ |
| `spawners` → `spawner palette` | `spnr` | | | | | | ✓ |
| `neuticles` → `neuticle palette` | `cpem` | | | | | ✓ | ✓ |

Also placed: `flocks` / `flock palette[]/reference` (`flck`, H3+; H2 `flocks` is a different block), H3 / ODST `mv … palette` blocks, Reach / H4 `map variant palettes`, H4 `scenario attached effects[]/{cutscene flag index, effect reference}`, `scenario attached lens flares[]/{cutscene flag index, lens flare reference}`, `scenario attached light cones[]/{cutscene flag index, light cone reference, color, size, intensity, intensity curve}`, `scriptable light rigs[]/{string, light rig}`.

**Placement element fields.**

- **CE** (flat): `type` (palette index), `name` (index into `object names`), `not placed`, `desired permutation`, `position`, `rotation` (euler), `appearance player index`, then per-type fields (`light fixtures`: `power group`, `position group`, `flags`, `color`, `intensity`, `falloff angle`, `cutoff angle`). No scale.
- **H2+**: `type`, `name`, then structs:
  - `object data/`: `placement flags`, `position`, `rotation` (euler), `scale`, `manual bsp flags`, `object id/{unique id, origin bsp index, type, source}`, `bsp policy`. H3+ add `node orientations`, `transform flags`, `light airprobe name`, `editor folder`, `parent id/{parent object, parent marker, connection marker}`, `can attach to bsp flags`. H4 changes `manual bsp flags` to a struct (`manual bsp flags/{references block, flags}`) and adds `Light Channels`, `gravity override` and script lists.
  - `permutation data/`: `variant name`, `active change colors`, `primary color`, `secondary color`, `tertiary color`, `quaternary color` (same H2 → H4; absent on equipment, sound scenery, effect scenery, creatures, lights).
  - Per type: `scenery data/`, `unit data/`, `weapon data/`, `equipment data/`, `device data/{power group, position group, flags}`, `machine data/`, `control data/`, `terminal data/`, `giant data/`, `crate data/`, `sound_scenery/`, `effect scenery data/` (H4: `effect size scale`), `light_fixture data/{color, intensity, falloff angle, cutoff angle}` (H2), `light data/{type, flags, lightmap type, lightmap flags, lightmap half life, lightmap light scale, target point, width, height scale, field of view, falloff distance, cutoff distance}`, `multiplayer data/` (H3+).
- `object names[]`: `name` (string in CE / H2 / H3 / ODST; string_id in Reach / H4), `object_type`, `scenario_datum_index`.

**Where placements physically are** `[kit]`: inline in the `.scenario` on CE `a10`, H2 `03a_oldmombasa`, H3 `020_base` (604 scenery, 833 crates, 1,094 decals), ODST `sc110` and Reach `m10`. H2 / H3 / ODST / Reach also carry `scenario resources[0]` pointing at `scenario_*_resource` tags; the kit's `resources/` folder holds them, and the inline blocks were populated in every scenario probed. **H4 splits a level into child scenarios**: `child scenarios[]/tag` (`scnr`); `ca_dropoff.scenario` has 8 children (`_objects`, `_decorators`, `_fx`, `_lightprobes`, …) and most placements live in the children. CE (`child scenarios[]/child scenario`; `a10` has 4) and H2 (`@child scenarios[]/child scenario`, with the `@`) have the same mechanism. No engine code merges children.

#### Decals, decorators, detail objects

| | Fields |
|---|---|
| `decals[]` | CE / H2: `decal type` (palette index), `yaw`, `pitch`, `position`. H3 / ODST: `decal palette index`, `rotation` (quat), `position`, `scale`. Reach: `manual bsp flags`, `scale x`, `scale y` in place of `scale`. H4: plus `flags`, `cull angle` |
| `decal palette[]` | `reference` (`deca` CE / H2; `decs` H3+); H4 adds `max static bucket size` |
| `decorators[0]` H3+ | `palette[]`, `sets[]/{decorator set (dctr), placements[]}`. `placements[]`: `position`, `type index`, `motion scale`, `ground tint`, `flags`, `rotation` (quat), `scale`, `tint color`, `original point`, `original normal`, `cluster index`, `cluster decorator set index`; H3 / ODST add `editor bound to bsp`, `runtime bsp index`, `block x`, `block y`; Reach / H4 `bsp index` |
| H2 decorators | `decorators[0]/{grid origin, cell count per dimension, cache blocks[]/cache block data[0]/{placements, decal vertices, decal indices, sprite vertices, sprite indices}, groups[], cells[], decals[]}` and `decorator palette[]/decorator set` (`DECR`) |
| `detail object collection palette[]` | `name` (`dobc`), all games |

`[kit]` On H3 `020_base` the scenario holds 31 decorator sets with placements, while the sbsp's runtime `decorator sets` and `decorator instance buffer` are empty (also empty on `s3d_edge`, Reach `condemned`, H4 `ca_dropoff_bsp01`). In kit tags the scenario placements are the source.

#### Atmosphere, weather, camera fx, wind, cluster assignment

| Game | Palettes and root references |
|---|---|
| CE | None on the scenario. On the sbsp: `fog palette[]/{name, fog, fog scale function}`, `fog regions[]/{fog palette, weather palette}`, `fog planes[]/{front region, plane, vertices}`, `weather palette[]/{name, particle system (rain), particle system scale function, wind, wind direction, wind magnitude, wind scale function}`; `clusters[]/{sky, fog, weather}` |
| H2 | `weather palette[]/{name, weather system (weat), wind, wind direction, wind magnitude, wind scale function}`; `atmospheric fog palette[]` (inline colours, distances, `patchy fog` (`fpch`), `mixers`); `planar fog palette[]/{name, planar fog}`; `screen effect references[]/screen effect` (`egor`); `interpolators` |
| H3, ODST | `atmospheric` (`skya`); `atmosphere[]/{name, Atmosphere Setting Index}`; `camera effects` (`cfxs`); `camera fx palette[]/{name, cluster camera_fx tag, flags, forced exposure, forced auto-exposure screen brightness, exposure min, exposure max, inherent bloom, bloom intensity}`; `weather palette[]/{name, wind direction, wind magnitude, wind scale function}`; `global screen effect` (`sefc`); `screen effect references`; `performance throttles` (`perf`); per-BSP `wind` |
| Reach | `atmosphere globals` (`atgf`), `old atmosphere` (`skya`), `atmosphere[]/{name, Atmosphere Setting Index, atmosphere (fogg)}`, same `camera fx palette`, `weather palette[]/{name, rain}`, `camera effects`, `global screen effect`, `global ssao` (`ssao`), `interpolators` (`sirp`), `atmosphere dumplings[]`, `weather dumplings[]` |
| H4 | as Reach without `old atmosphere`; `atmosphere[]/atmosphere` (`fogg`) only |

Per-cluster assignment (H2+): `scenario cluster data[bsp]/{bsp, cluster centroids[]/centroid, weather properties[]/type, atmospheric properties[]/type, camera fx properties[]/type}`. H2 names the fog one `atmospheric fog properties`.

#### Cubemaps, airprobes, lights

`cubemaps[]`: `cubemap position`, `cubemap resolution`; Reach / H4 add `name`, `manual bsp flags`, `reference points[]/{reference point, point index}`. Pixels are in the per-BSP bitmap; `[kit]` `020_base_020_bsp_000_cubemaps.bitmap` is 25 cube maps, `dxt5`, 128², 3 levels. `airprobes[]`: `airprobe position`, `airprobe name` (+ `manual bsp flags` H3 / Reach, `manual lighting` (`nclt`) Reach, `BSP index` H4). `cinematic lighting palette[]/{name, cinematic_lighting_tag}`. Reach / H4 `model references[]/model reference` (`hlmt`).

### B3. Structure BSP (`sbsp`) fields for drawing

#### Render data and materials

| Game | Geometry | Materials |
|---|---|---|
| CE | `lightmaps[]/{bitmap, materials[]}`; `materials[]/{shader, shader permutation, flags, surfaces, surface count, centroid, ambient color, distant light count, distant light 0 color, distant light 0 direction, distant light 1 color, distant light 1 direction, reflection tint, shadow vector, shadow color, plane, breakable surface, vertex buffers[2]/{count, offset}, uncompressed vertices, compressed vertices}`; root `surfaces[]/vertices[3]`; `lightmap bitmaps` (`bitm`); root `default ambient color`, `default distant light 0 color`, … | per `lightmaps[]/materials[]/shader` (`shdr` family) |
| H2 | `clusters[]/cluster data[0]/section/{parts, subparts, raw vertices, strip indices, vertex buffers}`; `parts[]/{type, flags, material, strip start index, strip length, first subpart index, subpart count, position}`; `instanced geometries definitions[]/render info/render data[0]/section/…` plus `bounding sphere center`, `bounding sphere radius`; `instanced geometry instances[]/{scale, forward, left, up, position, instance definition, flags, name, pathfinding policy, lightmapping policy}`; `water definitions[]` (`shader`, `section`, sun / reflection / refraction colours, `fog near`, `fog far`, …) | `materials[]/{old shader, shader, properties, breakable surface index}` |
| H3, ODST | `render geometry/{meshes, compression info, part sorting position, per mesh temporary, per mesh node map, per mesh subpart visibility, per_mesh_prt_data, per_instance_lightmap_texcoords, api resource}`; `meshes[]/{parts, subparts, vertex buffer indices[8], index buffer index, mesh flags, rigid node index, vertex type, PRT vertex type, index buffer type, instance buckets, water indices start}`; `parts[]/{render method index, transparent sorting index, index start, index count, subpart start, subpart count, part type, part flags, budget vertex count}`; `per mesh temporary[]/{raw vertices, raw indices, raw water data, parameterized texture width, parameterized texture height, flags}`; `clusters[]/mesh index`; `resource interface/raw_resources[0]/raw_items/instanced geometries definitions[]/{mesh index, compression index, bounding sphere center, bounding sphere radius, global lightmap resolution scale, …}`; `instanced geometry instances[]/{scale, forward, left, up, position, instance definition, flags, lightmap texcoord block index, world bounding sphere center, world bounding sphere radius, name, lightmapping policy, lightmap resolution scale, fade pixels start, fade pixels end, cubemap 0 bitmap index, cubemap 1 bitmap index, cubemap blend factor}` | `materials[]/{render method, properties[]/{type, real-value}, imported material index, breakable surface index}` |
| Reach | as H3, plus `per mesh temporary[]/{raw indices32, raw imposter data, raw instance imposter verts, per vertex lighting vertex size}`, `meshes[]/lighting policy`, `parts[]/{specialized render, tessellation}` with `index start` / `index count` as i32; `render geometry/{per_instance_lightmap_texcoords_vertex_buffer, water bounding box block}`. Instances carry their own `mesh_index`, `compression_index`, `bounds x0…z1`, `imposter policy`, `cubemap sample 0/{cluster, cluster cubemap index, cubemap point index, bitmap index}`; no `lightmap texcoord block index`. `instance imposters` (`iimz`) | `materials[]/{render method, imported material index, lightmap resolution scale, lightmap additive transparency color, lightmap traslucency tint color, lightmap analytical light absorb, lightmap normal light absorb, lightmap flags, breakable surface index, lightmap chart group index}` |
| H4 | as Reach, plus `raw vertices[]/texcoord1`, `vertex buffer indices[9]`, `raw blendshapes`, `render geometry/{PCA Mesh Indices, Optional PVS data, water structured buffers}`. Definitions shrink to `{checksum, flags, mesh index, compression index, global lightmap resolution scale, external_index}`. Instances add `Light Channels`, `imposter brightness`, `streaming priority`, `cubemap 0 bitmap index`, `group_index`, `source file name`. `external references[]` (`prefab reference` (`prfb`), transform, `mesh count`, `mesh block index`, overrides). Root `structure lighting_info` (`stli`), `structure meta data` (`smet`), `emissive materials[]` | `render method` accepts any group |

`[kit]` H4 `ca_dropoff_bsp01`: 1,642 meshes, 1,633 definitions, 1,803 instances and 397 `external references`. The prefab geometry is baked into the sbsp's own meshes; whether a preview ever needs the `prfb` tag itself is `[inferred: no]`.

#### Cluster fields

| Game | `clusters[]` |
|---|---|
| CE | `sky`, `fog`, `background sound`, `sound environment`, `weather`, `transition structure bsp`, `subclusters[]/{world bounds x, world bounds y, world bounds z, surface indices}`, `first lens flare marker index`, `lens flare marker count`, `surface indices`, `mirrors[]/{plane, shader, vertices}`, `portals` |
| H2 | `section info/…`, `cluster data`, `bounds x`, `bounds y`, `bounds z`, `scenario sky index`, `media index`, `scenario visible sky index`, `scenario atmospheric fog index`, `planar fog designator`, `visible fog plane index`, `weather`, `flags`, `portals`, `instanced geometry indices` |
| H3, ODST | `bounds x/y/z`, `scenario sky index`, `atmosphere index`, `camera fx index`, `weather`, `runtime first decal index`, `runtime decal cound`, `flags`, `portals[]/portal index`, `mesh index`, `seam indices`, `decorator groups[]`, `pvs bound object identifiers`, `pvs bound object references`, `cluster cubemaps[]/{cubemap position, scenario cubemap index, cubemap bitmap index}` |
| Reach | as H3 with `weather index` in place of `weather`; plus `instance imposter cluster mopp index`, `cheap light marker refs`; `cluster cubemaps[]/{scenario cubemap index, cubemap bitmap index, reference points}` |
| H4 | as Reach **without** `scenario sky index` |

`decorator groups[]`: `decorator placement count`, `decorator set index`, `decorator instance buffer index`, `decorator instance buffer offset`, `position bounds min`, `bounding sphere radius`, `position bounds size`, `bounding sphere center`, `model start index`.

#### Portals, markers, environment objects, palettes, decals

| Block | Fields |
|---|---|
| `cluster portals[]` | `back cluster`, `front cluster`, `plane index`, `centroid`, `bounding radius`, `flags`, `vertices`; Reach / H4 add `oriented bounds/{center, extents, orientation}` |
| `markers[]` | CE / H2 / H3 / ODST: `name`, `rotation`, `position`. Reach / H4: `marker type`, `marker parameter`, `rotation`, `position` |
| `marker light palette[]` H3+ | `light tag` (`ligh`), with `marker light palette index` |
| `cheap light references[]` Reach / H4 | `marker index`, `cheap light` (`gldf`) |
| `widget references[]` H3+ | `marker index`, `widget ref` (`lswd`) |
| `environment object palette[]` | H2: `definition` (`scen`), `model`. H3 / ODST / Reach: `definition` (`obje`), `model` (`mode`). H4: block is `(DEPRECATED) environment object palette`; live data in `smet` `Object Palette` / `Objects` |
| `environment objects[]` | `name`, `rotation` (quat), `translation`, `palette_index`, `unique id`, `exported object type`, `scenario object name`; `scale` from H3; `variant name` in Reach |
| H3 / ODST sbsp palettes | `weather palette`, `atmosphere palette[]/{name, Atmosphere Setting Index}`, `camera fx palette` (same shape as the scenario's). Gone from the sbsp in Reach / H4 |
| `runtime decals[]` | CE / H2: no named fields. H3 / ODST: `decal palette index`, `rotation`, `position`, `scale`. Reach / H4: `manual bsp flags`, `scale_x(scale}`, `scale_y` (+ `cull angle` H4) |
| Reach / H4 preplaced decals | `preplaced decal sets[]`, `preplaced decals[]/{index start, index count, vertex start, vertex count, definition block index, spirit corner, spirit size}`, `preplaced decal geometry` (a render geometry struct). Empty on the two kit BSPs probed |
| `detail objects[]` | `cells`, `instances`, `counts`, `z reference vectors` (all games) |
| CE only | `lens flares[]/lens flare`, `lens flare markers[]/{position, direction i-component, direction j-component, direction k-component, lens flare index}`, `fog planes`, `fog regions`, `fog palette`, `weather polyhedra` |
| H2 only | `fog planes[]/{scenario planar fog index, plane, flags, priority}`, `precomputed lighting[]`, `lightmaps[]/bitmap group` |
| `sky owner cluster[]` H2+ | `cluster owner` |
| `transparent planes[]` H2+ | `section index`, `part index`, `plane` |

H2's sbsp has **two root fields named `decorators`**: a tag reference (`DECP`) and a block. `field_path("decorators")` returns the first; the block needs the `Type:name` filter.

### B4. Lightmap chain per game

| Game | Chain | Lightmap UVs | Which texture a cluster or instance uses |
|---|---|---|---|
| CE | sbsp `lightmap bitmaps` → bitmap; `lightmaps[i]/bitmap` = image index | second vertex array in `uncompressed vertices` (20 bytes: normal + uv) after `vertex buffers[0]/count` × 56 bytes; count in `vertex buffers[1]/count` | `lightmaps[i]` groups materials by lightmap image |
| H2 | scenario `structure bsps[]/structure lightmap` → `ltmp` `lightmap groups[]/bitmap group` → bitmap | `lightmap groups[]/clusters[c]/cache data[0]/geometry/raw vertices[]/primary lightmap texcoord`; instances under `poop definitions[d]/cache data[0]/…` and `geometry buckets[]/raw vertices`. `[kit]` the sbsp's own `primary lightmap texcoord` is 0,0; the ltmp copy holds real values | `cluster render info[c]/{bitmap index, palette index}`, `instance render info[i]/{bitmap index, palette index}`, `instance bucket refs[]`, `section palette[]`, `scenery object info[]`, `lighting environments[]` (SH per sample point) |
| H3, ODST | scenario `new lightmaps` → `sLdT` `per-pxiel lightmap BSPs[]/lightmap bsp data reference` and `per-vertex lightmap BSPs[]/…` → `Lbsp` | `Lbsp` `imported geometry/per mesh temporary[]/raw vertices[]/lightmap texcoord` for clusters; `imported geometry/per_instance_lightmap_texcoords[]/texture coordinates[]/lightmap texcoord` for instances, indexed by sbsp `instanced geometry instances[]/lightmap texcoord block index` | `Lbsp` `lightprobe texture reference`, `dominant light intensity texture reference` (both `bitm`), `clusters[]/{lightprobe texture array index, pervertex block index}`, `instances[]/{lightprobe texture array index, pervertex block index, probe block index}`, `bsp per-vertex data[]/lightprobe data`, `probes[]`, `compression vectors[18]/vector`, `bsp reference index`. `sLdT` also holds `airprobes[]`, `scenery probes[]`, `device machine probes[]` |
| Reach | scenario `new lightmaps` → `sLdT` `lightmap BSP references[]/lightmap bsp data reference` → `Lbsp` | as H3 | `Lbsp` `faux sh3 texture reference`, `light direction texture reference`, `light intensity texture reference`, `perpixel compression scalar`, `bsp per-vertex data[]/{full lightprobe data, converted lightprobe, vertex buffer hdr scale}`, `clusters[]` (+ `pervertex block offset`), `instances[]` (+ `analytical light index`). Also `wetn` |
| H4 | as Reach | as H3 | `Lbsp` `hybrid probe data per-pixel color / direction / analytic / overlay micro / overlay macro / refinement dxt3a`, `hybrid vMF probe data per-vertex 565`, `… lite 565`, four compression scalars, `floating shadow light direction`, `floating shadow light intensity`, `instances[]` (+ `mesh index`, `per-vertex lightprobe texture offset`), `shadow geometry`, `Dynamic Light Shadow Geometry`, `forge per-pixel color`, `forge per-pixel sun` |

`[kit]` On H3 `020_bsp_000` the Lbsp's `imported geometry` is a mesh-for-mesh copy of the sbsp's `render geometry` (165 meshes, 93 per-instance texcoord blocks in both), and the sbsp copy also carries `per_instance_lightmap_texcoords`. Sampled values matched on one instanced mesh; the cluster meshes' lightmap UVs were not compared. `[kit]` Reach `m10_000`'s Lbsp has all three texture references NONE and 303 per-vertex blocks, so that BSP is lit per vertex only.

---

## Gaps for a level preview

1. **No scenario model.** Placements, palettes, object names, skies, zone sets, decals, decorators, cluster palettes, cubemaps and child-scenario merging are all unread. H4 needs child scenarios; CE and H2 can use them.
2. **No native CE or H2 structure decode.** The JMS / ASS scenes drop lightmap UVs and all per-vertex lighting, H2 tangents and second UVs, and all CE per-material lighting.
3. **No lightmap reader for any game.** One unused UV helper for H3+ instances; nothing for CE's vertex stream, H2's `ltmp`, or the `sLdT` / `Lbsp` cluster and instance tables. The layer packing of the lightprobe arrays is not in the engine.
4. **The gen3 derived mesh drops what a level needs:** part flags (water, per-vertex-lightmap parts), mesh flags, water vertex data, PRT blobs, H4 `texcoord1`, and every cluster field except `mesh index`.
5. **No typed readers** for sky, atmosphere, fog, weather, camera fx, wind, water, decals, lights, lens flares or cubemaps.
6. **Bitmap decode is 8-bit only.** HDR needs the raw bytes; H2's three float formats have no variant.
7. **Whole-tag materialisation** at roughly 7–14× file size in peak RSS, with by-name field lookups per vertex. `object-simulator` holds the typed-decode answer but is unmerged and has no renderer-facing readers.

## Not determined

- Why peak RSS is that multiple of file size; `TagFile::heap_size()` was not run (it needs a build).
- Per-vertex decode time of `extract_sbsp_render_geometry_meshes` on a large BSP.
- How SH / vMF data is packed in the H3 `…_16f_lp_array_dxt5` layers and the H4 hybrid textures; the meaning of `compression vectors`.
- Whether H2 MCC lightmaps use `section palette` / `palette index` when the bitmap is `a8r8g8b8`.
- Whether the sbsp's own `lightmap texcoord` is populated on H3+ cluster meshes or only in the Lbsp copy.
- What `chocolate_mountain_new` contributes at draw time.
- Whether H2A kit tags behave as H4's: no `halo2amp_mcc` tags are on this machine, only the matching definitions.
- Whether scenario resource tags can ever be newer than the inline blocks in a kit.
