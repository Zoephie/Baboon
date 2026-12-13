# Scenario preview, Phase 1: the build design and the package split

> **Current state (2026-12-12): OpenGL is gone; the app is wgpu only.** The GL
> preview, its harness and its oracle pictures were deleted (GL removal P1–P6),
> and so were the `wgpu-preview` feature, `BABOON_RENDERER`, eframe's `glow`
> backend and the egui fork patch. wgpu, `blam-sim` and
> `blam-tags-definitions` are plain dependencies. wgpu is built without its
> default features: DX12 (with DXC linked in, `static-dxc`, as the Windows CI
> gates), Metal and Vulkan, plus naga's GLSL and WGSL front ends; there is no
> `gles` fallback. eframe uses `wgpu_no_default_features`. The object picture
> gates compare against recorded wgpu pictures (`next/harness/object_goldens.rs`;
> the GL pictures were archived outside the repo). The HLSL→GLSL emitter and
> the Halo CE / Halo 2 GLSL intermediates stay, because naga reads GLSL. The
> design below is the record of how the wgpu renderer was brought in beside
> GL; where it describes GL, the feature or a backend choice per run, that is
> history.

Status: a design only. I changed no files and built nothing. Paths are absolute unless they sit under a named crate root. Engine root: `/Users/camden/Source/blam-tags-objsim` (a worktree of `/Users/camden/Source/blam-tags`, branch `scenario-preview` = master + object-simulator, head `99b92e1`). Baboon root: `/Users/camden/Source/Baboon-local` (branch `scenario-preview` = main `742bf452`). Ares: `/Users/camden/Source/MonkeyNuts/Ares/source`.

---

## 0. Facts this design rests on (checked in the code)

- **`blam-sim` is a skeleton.** Its `lib.rs` declares 12 modules; all but `tag_files` are one-line stubs. `tag_files::TagCache` reads loose kit files, decodes them through `blam_tags_definitions::decode_group` and caches them as `Rc<LoadedTag>`. That makes it `!Send`, and it keeps every tag forever.
- **Generated types exist for every level group across all games.** The generated module tree is in `target/release/build/blam-tags-definitions/*/out/definitions.rs`. Examples:
  - `scenario::scenario_definitions::{Scenario, ScenarioZoneSet, ScenarioZoneSetPvs, ScenarioZoneSetStructureBspPvs, ClusterAudioBitVectorBlock, …}`
  - `structures::structure_bsp_definitions::{StructureBsp, StructureCluster, ClusterPortal, StructureLeaf, StructureSurfaceToTriangleMapping, …}`
  - `physics::collision_bsp_definitions::{CollisionBsp, Bsp3dNode, PlanesBlock, CollisionLeaf, LargeLeavesBlock, Bsp3dKdSupdernodesBlock, CollisionBspV0/V1 (Halo 2)}`
  - `scenario::scenario_lightmap_definitions`, `scenario::scenario_resource_definitions`, `structures::{structure_seam_definitions, instanced_geometry_definitions}`, and `classic::scenario_structure_lightmap` (Halo 2).
  - The group table decodes `scenario` and `scenario_structure_bsp` for all seven games, and the `scenario_*_resource` groups for H2, H3, ODST and Reach.
- **Partial decode is possible.** `TagStructDecode::decode_struct(s: TagStruct, path, cx)` decodes any sub-struct, so a reader can walk the raw tag to one block and decode only its elements. Large BSPs must never be decoded whole into Rust structs.
- **Engine readers to reuse:**
  - `blam_tags::render_model::{extract_sbsp_render_geometry_meshes, extract_render_geometry_meshes_at, extract_per_instance_lightmap_uvs, RenderMesh, RenderVertex (has lightmap_texcoord, vert_color)}`
  - `blam_tags::bitmap::{Bitmap, BitmapImage::pixel_bytes, subresource_offset, BitmapFormat}`
  - `blam_tags::collision_codec::{unpack_node3d, unpack_child24, …}`
  - `blam_tags::math::{RealPoint3d, RealVector3d, RealPlane3d, RealMatrix4x3, …}`
  - There is no public collision query on a tag read from disk, for any layout.
- **Baboon:**
  - `Cargo.toml` pins `blam-tags` by git rev `2e45a3e` and patches all ten egui crates to the fork. `wgpu 30.0.0` and `naga 30.0.0` are already in `Cargo.lock` through `egui-wgpu`.
  - The emitters are `src/core/hlsl/emit.rs` (`translate(program, entry, stage, &TranslateOptions)`, which writes `#version 410 core`), `src/core/shader_translate/{ce.rs (translate_fx), h2.rs (translate), mod.rs}`, and the GL-only text patches in `src/app/model_preview/gen3/shaders/pass.rs`.
  - The three OpenGL uses outside the preview are `src/app/shell/startup.rs:96-103` (`Renderer::Glow`, `depth_buffer: 24`), `src/app/shell/frame/mod.rs:22` (`on_exit(&mut self, _gl: Option<&glow::Context>)`) and `src/app/tests/shots.rs` (an `egui_glow::Painter` on `headless_gl()`).
  - The viewport adds an `egui_glow::CallbackFn` in `src/app/model_preview/viewport/mod.rs`. The app constructor takes `cc: &eframe::CreationContext` at `src/app/mod.rs:258`.
- **Kit variables disagree.** Baboon's `src/core/test_kits.rs` expects `BLAM_TEST_*` to name the kit's **tags folder**. The engine's `blam_tags::test_kits::kit_tags` accepts either the root or the tags folder. `blam-sim/tests/tag_cache.rs` does `root.join("tags")`. Engine tests should go through `blam_tags::test_kits::kit_tags`.
- **The definitions submodule pointer (`558b6af`) exists only locally.** So Baboon cannot consume the engine branch through git. It has to use paths (§2.9).

---

## 1. Engine (blam-tags workspace)

### 1.1 Rules

1. **Where things live.** GPU-free level logic goes in `blam-sim`, in modules named after Ares's real folders: `scenario/`, `structures/`, `visibility/`, `physics/` (Ares keeps `bsp3d.cpp`, `bsp2d.cpp`, `collision_bsp.cpp`, `collision_instanced_geometry.cpp` and `collisions.cpp` there; there is no `collision/` folder), `geometry/` (Ares `geometry_definitions`, `geometry_sampling`, `lightprobe_definitions`), `bitmaps/` and `objects/`. Where Ares has no counterpart (CE, H2, H4), the file sits beside the generic one with a game suffix: `_halo1`, `_halo2`, `_halo4`, as the generated keys do (`halo1:`, `halo2:`).
2. **A rule to amend (owner decision, done in P0).** `blam-sim/src/lib.rs` says the crate "reads tags only through the generated definitions". Proposed amendment: *metadata* goes through generated types, decoded per block with `decode_struct`. *Bulk data* (raw vertices and indices, packed BSP nodes, bitmap pixels) goes through blam-tags' existing decoders. Without this, an sbsp would be decoded into tens of millions of small structs.
3. **Outputs are owned and `Send`.** No `Rc` and no `TagFile` borrows, so Baboon can build a level on a worker and hand it back.
4. **Decode and drop.** Every reader takes `&TagFile`/`TagStruct` and returns compact owned data. The caller drops the parsed tag before reading the next one (a parsed tag peaks at 7–14 times its file size).
5. **Tests.** Kit-gated through `blam_tags::test_kits::kit_tags("BLAM_TEST_H3EK")` etc. Each gate prints counts and has one case that must disagree. Every gate runs in `--release`.

### 1.2 Module map

| Module / file (blam-sim/src/…) | Ares counterpart | Content | Generic or per family |
|---|---|---|---|
| `tag_files/mod.rs` (P0 change) | `tag_files/` | `TagProvider` trait; `decode_block::<T>`, `decode_struct_at::<T>`; transient reads | generic |
| `scenario/scenario_constants.rs` (P0) | `scenario_constants.h` | `LevelFamily`, `BspIndex`, `BspMask`, `ZoneSetIndex` | shared |
| `structures/structure_bsp_constants.rs` (P0) | `structure_bsp_constants.h` | `ClusterReference`, `LeafIndex` | shared |
| `scenario/scenario.rs` | `scenario.cpp` | `ScenarioModel`, `scenario_load` | generic, by `LevelFamily` |
| `scenario/scenario_resources.rs` | `scenario_resource_definitions.h` | resource-tag merge, index remap | H2 (16-type table), H3/ODST/Reach (19 types) |
| `scenario/scenario_children_halo1.rs`, `scenario_children_halo4.rs` | none | child-scenario append (CE MCC; H4 pre-order with remap) | CE, H4 |
| `scenario/structure_meta_halo4.rs` | none | **extension point only**: signature plus `unimplemented` note | H4 (Phase 5) |
| `scenario/scenario_zone_sets.rs` | `scenario_zone_sets.cpp` | Sapien's zone-set postprocess, initial selection | gen3; CE/H2 = BSP 0 |
| `scenario/scenario_sky.rs` | `scenario_sky.cpp` | skies, attached sky per cluster | gen3 / classic |
| `scenario/scenario_pvs.rs` | `scenario_pvs.cpp` | stale-PVS test, audio-cluster and attached-sky repair | H3/ODST (rule from T `0x140991EF0`), Reach (version 11) |
| `scenario/scenario_lightmap.rs` | `scenario_lightmap_definitions.cpp` | sLdT/Lbsp records, valid-copy choice | H3/ODST, Reach, H4 |
| `scenario/scenario_zone_state.rs` | `scenario_zone_state.cpp` | `Level`: the active zone set's BSPs assembled (E-A stage 2) | generic |
| `objects/object_placement.rs` | `object_placement.cpp` | creation rules, BSP membership, devices at rest | generic plus per-family flag tables |
| `structures/structures.rs` | `structures.cpp` | `StructureBspModel` (clusters, instances, materials, leaves, markers) | gen3 generic |
| `structures/structures_halo1.rs`, `structures_halo2.rs` | none | native CE/H2 structure decode (replaces JMS/ASS) | CE, H2 |
| `structures/structure_seams.rs` | `structure_seams.cpp` | seam map (0.2-unit centre match), root clusters | gen3 |
| `structures/cluster_partitions.rs` | `cluster_partitions.cpp` | `structure_clusters_in_sphere`, `sphere_intersects_cluster_portal` | generic |
| `geometry/geometry_definitions.rs` | `geometry_definitions.cpp` | `LevelGeometry`: meshes keeping cluster, instance and part identity | gen3 |
| `geometry/geometry_definitions_halo1.rs`, `_halo2.rs` | none | CE `uncompressed vertices` (56 + 20 bytes); H2 sections and the lightmap-copy swap | CE, H2 |
| `geometry/lightprobe_definitions.rs` | `lightprobe_definitions.h` | SH and vMF probe types, per-vertex raw halves | per family |
| `geometry/geometry_sampling.rs` | `geometry_sampling.cpp` | **Phase 2** (CPU lightmap sampler); file created empty | — |
| `bitmaps/bitmap_stored.rs` | `bitmaps/` | `StoredBitmap`: format, kind, dimensions, mips, order, bytes as stored | generic |
| `physics/bsp3d.rs` | `bsp3d.cpp` | `bsp3d_test_point` over three node encodings plus H4 kd supernodes | generic over layout |
| `physics/bsp2d.rs` | `bsp2d.cpp` | 2-D BSP inside leaves (surface lookup) | generic |
| `physics/collision_bsp.rs` | `collision_bsp.cpp` | `CollisionBspModel`; `collision_bsp_test_vector` | three layouts |
| `physics/collision_instanced_geometry.rs` | `collision_instanced_geometry.cpp` | rays against instance definitions with transforms | gen3 |
| `physics/collisions.rs` (stub in P0) | `collisions.cpp` | `LevelCollision`; traits `LeafLocator`, `BspPointQuery` (frozen in P0) | generic |
| `visibility/visibility_projections_and_volumes.rs` | same name | projection, volumes, `volume_test_sphere` | generic |
| `visibility/visibility_portal_traversal.rs` | same name | the per-frame flood (gen3) with family limits | H3/ODST (audio), Reach/H4 (root clusters, 4-plane instance volumes), H2 limits |
| `visibility/visibility_portal_traversal_halo1.rs` | none | CE depth-first walk with PVS pre-test and the 0.1 near-side rule | CE |
| `visibility/visibility_portal_activation.rs` | same name | door portals, from the `portal=>device mapping` (gen3) or the nearest door machine (H2/Reach/H4) | per family |
| `visibility/visibility_collection.rs` | same name | `PortalGraph`, `VisibilityRegion`, starting-cluster rule, instance fade (36/30 px) | generic |

### 1.3 Public types and functions (sketch)

```rust
// scenario/scenario_constants.rs (P0, frozen)
pub enum LevelFamily { Halo1, Halo2, Halo3 /* + ODST */, Reach, Halo4 /* + H2A */ }
impl LevelFamily { pub fn of(game: GameId) -> Option<Self>; }
#[derive(Clone, Copy, Default)] pub struct BspMask(pub u32);
pub type BspIndex = u8; pub type ZoneSetIndex = u16;
// structures/structure_bsp_constants.rs (P0, frozen)
#[derive(Clone, Copy, PartialEq, Eq, Hash)] pub struct ClusterReference { pub bsp: BspIndex, pub cluster: u16 }

// tag_files/mod.rs (P0, frozen)
pub trait TagProvider {
    fn game(&self) -> GameId;
    fn read_tag(&mut self, group: &str, path: &str) -> Result<TagFile, TagLoadError>; // raw, uncached
}
pub struct KitFolder { /* today's file logic */ }           // impl TagProvider
pub fn decode_struct_at<T: TagStructDecode>(root: TagStruct<'_>, path: &str, game: GameId) -> Option<(T, DecodeReport)>;
pub fn decode_block<T: TagStructDecode>(root: TagStruct<'_>, block: &str, game: GameId) -> (Vec<T>, DecodeReport);
impl TagCache { pub fn with_provider(p: Box<dyn TagProvider>, definitions: PathBuf) -> Self; pub fn forget(&mut self, group: &str, path: &str); }

// physics/collisions.rs (P0 stub, frozen traits; body E-C)
pub trait LeafLocator { fn cluster_at(&self, active: BspMask, p: RealPoint3d) -> Option<ClusterReference>; }
pub trait BspPointQuery { fn bsps_touching_sphere(&self, active: BspMask, c: RealPoint3d, r: f32) -> BspMask; fn bsp_containing(&self, active: BspMask, p: RealPoint3d) -> Option<BspIndex>; }
```

**E-A Scenario** (`scenario/`, `objects/object_placement.rs`):

```rust
pub struct ScenarioModel {
    pub game: GameId, pub family: LevelFamily, pub path: String,
    pub bsps: Vec<ScenarioBsp>,                // path, lightmap ref, default sky, cubemap bitmaps, wind, default instance fade
    pub zone_sets: Vec<ZoneSet>,               // name, bsp_mask, pvs_index, flags (by option name)
    pub zone_set_pvs: Vec<ZoneSetPvs>,         // checksums, version, audio arrays, attached/visible sky, portal=>device map
    pub skies: Vec<ScenarioSky>,
    pub placements: Vec<Placement>,            // one list, tagged by ObjectType; palette resolved to TagRef
    pub object_names: Vec<ObjectName>, pub device_groups: Vec<DeviceGroup>,
    pub decals: Vec<ScenarioDecal>, pub decorators: Vec<DecoratorSet>, pub light_volumes: Vec<LightPlacement>,
    pub cubemaps: Vec<ScenarioCubemap>, pub cluster_data: Vec<ScenarioClusterData>,
    pub atmosphere_palette: Vec<TagRef>, pub camera_fx_palette: Vec<TagRef>, pub weather_palette: Vec<TagRef>,
    pub cutscene_flags: Vec<CutsceneFlag>,     // audio_cluster* naming for PVS repair
    pub structure_seams: Option<TagRef>, pub lightmap: Option<TagRef>, pub global_lighting: Option<TagRef>,
    pub merges: MergeLog,                      // what came from which resource or child scenario
}
pub struct Placement { pub kind: ObjectType, pub definition: Option<TagRef>, pub name: Option<u16>,
    pub position: RealPoint3d, pub rotation: RealEulerAngles3d, pub scale: f32,
    pub flags: PlacementFlags /* by option name: not_automatically, startup, never_placed, pvs_bound, dead, … */,
    pub stored_can_attach: BspMask, pub manual_bsps: BspMask, pub origin_bsp: Option<BspIndex>,
    pub unique_id: u32, pub source: PlacementSource, pub editor_folder: Option<u16>, pub parent: Option<ParentRef>,
    pub variant: Option<String>, pub change_colors: Option<[RealRgbColor; 4]>,
    pub device: Option<DeviceData>, pub multiplayer: Option<MultiplayerData> }

pub fn scenario_load(p: &mut dyn TagProvider, path: &str) -> Result<ScenarioModel, ScenarioError>;
pub fn scenario_postprocess_zone_sets(m: &mut ScenarioModel, mode: ZoneSetMode /* Editor | Cache */);
pub enum BspSelection { ZoneSet(ZoneSetIndex), SingleBsp(BspIndex) }
pub fn sapien_initial_selection(m: &ScenarioModel) -> BspSelection;    // zone set 0; CE/H2: BSP 0
pub fn active_bsps(m: &ScenarioModel, s: BspSelection) -> BspMask;
// objects/object_placement.rs
pub struct CreationOptions { pub not_automatically: bool /* Sapien checkbox, default off */, pub game_mode: Option<GameModeFilter> }
pub struct CreatedObject { pub placement: u32, pub bsps: BspMask, pub device_position: Option<f32> }
pub fn objects_create_from_scenario(m: &ScenarioModel, active: BspMask, o: &CreationOptions, q: &dyn BspPointQuery) -> Vec<CreatedObject>;
// stage 2: scenario/scenario_zone_state.rs
pub struct Level { pub scenario: ScenarioModel, pub active: BspMask, pub bsps: Vec<LoadedBsp>, pub collision: LevelCollision,
                   pub portals: PortalGraph, pub objects: Vec<CreatedObject> }
pub struct LoadedBsp { pub index: BspIndex, pub structure: StructureBspModel, pub geometry: LevelGeometry, pub lightmap: Option<LightmapBsp> }
pub fn level_load(p: &mut dyn TagProvider, scenario: &str, sel: Option<BspSelection>, o: &CreationOptions) -> Result<Level, LevelError>;
```

Per family: resource merge for H2/H3/ODST/Reach (the resource wins; inline blocks count only where the reference is NONE); child append for CE and H4; H4 `structure_meta` and prefab BSP merges are named extension points only. Placement flags are read **by option name** (H3 files carry 12 options while the binaries test 9 bits). Creation follows Sapien:
- `not automatically` placements are created only under the option.
- The BSP test is bypassed for `startup` placements, and for placements whose parent exists.
- Palette NONE is skipped.
- No multiplayer filter in the editor path (game-mode filtering only as an option).
- CE creates every placement with a valid palette entry.

Generated vs raw: everything through generated types (`Scenario`, the `scenario_*_resource` groups). Scenario tags are megabytes, not hundreds of megabytes.

**E-B Structure and lightmap readers** (`structures/structures*.rs`, `geometry/*`, `scenario/scenario_lightmap.rs`, `bitmaps/bitmap_stored.rs`):

```rust
pub struct StructureBspModel { pub game: GameId, pub import_checksum: u32,
    pub clusters: Vec<StructureClusterInfo>,   // mesh, portal indices, sky index, stored atmosphere/fx/weather, flags, instance buckets, decorator groups, seam indices
    pub instances: Vec<InstanceInfo>,          // definition, RealMatrix4x3 + scale, flags, lightmapping policy, lightmap texcoord block, cubemap index, world sphere, fade px, name
    pub definitions: Vec<InstanceDefinitionInfo>, // mesh, compression index, bounds
    pub materials: Vec<TagRef>, pub leaves: Vec<u8> /* leaf -> cluster */, pub markers: Vec<StructureMarker>,
    pub environment_objects: Vec<EnvironmentObject>, pub water: Vec<WaterPartRef> }
pub enum GeometrySource { LightmapCopy, Structure, PerVertexSet }
pub struct LevelGeometry { pub source: GeometrySource, pub meshes: Vec<LevelMesh> }
pub struct LevelMesh { pub vertices: Vec<LevelVertex>, pub indices: Vec<u32>, pub parts: Vec<LevelPart>,
    pub subparts: Vec<RenderMeshSubpart>, pub vertex_type: MeshVertexType, pub prt: Option<PrtStream>,
    pub owner: MeshOwner /* Cluster(u16) | InstanceDefinition(u16) */, pub per_vertex_lighting_offset: Option<u32> }
pub struct LevelVertex { pub position: RealPoint3d, pub texcoord: RealPoint2d, pub normal: RealVector3d,
    pub tangent: RealVector3d, pub binormal: RealVector3d, pub lightmap_texcoord: RealPoint2d, pub color: RealVector3d }
pub struct LevelPart { pub material: u16, pub index_start: u32, pub index_count: u32, pub part_type: GeometryPartType,
    pub part_flags: PartFlagsByName /* is_water_surface, per_vertex_lightmap_part, … */, pub sort: Option<SortingPosition> }
pub enum LightmapKind { Halo1Pages { bitmap: TagRef }, Halo2 { bitmaps: TagRef, truecolor: Option<TagRef> },
    Halo3Sh { lightprobe: TagRef, intensity: TagRef, compression: [RealVector4d; 5] },
    ReachDualVmf { a: TagRef, b: TagRef, scale: f32 }, Halo4Vmf { textures: Vec<TagRef> } }
pub struct LightmapBsp { pub kind: LightmapKind, pub clusters: Vec<LightmapRecord>, pub instances: Vec<LightmapRecord>,
    pub per_vertex: Vec<PerVertexBlock>, pub probes: Vec<Sh9Rgb>, pub airprobes: Vec<AirProbe>,
    pub scenery_probes: Vec<ObjectProbe>, pub machine_probes: Vec<ObjectProbe>, pub per_instance_uvs: Vec<PerInstanceLightmapUvs> }
pub enum LightmapRecordKind { None, PerPixel, PerVertex, Probe, Prt, DefaultSky }  // per part / instance
pub fn structure_bsp_read(sbsp: &TagFile, game: GameId) -> Result<StructureBspModel, StructureError>;
pub fn lightmap_bsp_valid(sbsp: &StructureBspModel, lbsp: &TagFile) -> bool;   // checksum, mesh counts, both bitmaps set
pub fn level_geometry_read(sbsp: &TagFile, lbsp: Option<&TagFile>, game: GameId) -> Result<LevelGeometry, StructureError>;
pub fn lightmap_bsp_read(lbsp: &TagFile, game: GameId) -> Result<LightmapBsp, StructureError>;
pub fn structure_bsp_read_halo1(sbsp: &TagFile) -> Result<(StructureBspModel, LevelGeometry, LightmapBsp), _>;
pub fn structure_bsp_read_halo2(sbsp: &TagFile, ltmp: Option<&TagFile>) -> Result<(StructureBspModel, LevelGeometry, LightmapBsp), _>;
pub fn stored_bitmap(tag: &TagFile, image: usize) -> Result<StoredBitmap, BitmapError>;  // bytes as stored, no decode
```

Generated vs raw: metadata (clusters, instances, materials, leaves, Lbsp records, probes) is decoded per block with `decode_block`. Vertices go through `extract_render_geometry_meshes_at(root, "imported geometry")` for the Lbsp copy, else `extract_sbsp_render_geometry_meshes` with the definition's compression bounds. The reader then copies `lightmap_texcoord`/`vert_color` and attaches `part flags`, which the derived layer drops today (01 §A2). CE uses the uncompressed vertex blob at stride 56 plus 20. H2 uses section data; draw the lightmap tag's copy when its checksum matches, and take parts as lists (5-h2 §C1). Pixels come from `BitmapImage::pixel_bytes`.

**E-C Collision** (`physics/*`):

```rust
pub enum Bsp3dNodes { Classic(Vec<[i32; 3]>), Small(Vec<i64>) /* plane s16, back/front s24, bit 23 = leaf */,
                      Large(Vec<[i32; 3]>) /* negative = leaf */ }
pub struct CollisionBspModel { pub planes: Vec<RealPlane3d>, pub nodes: Bsp3dNodes, pub supernodes: Option<Vec<KdSupernode>>,
    pub leaves: Vec<CollisionLeaf>, pub bsp2d_refs: Vec<Bsp2dRef>, pub bsp2d_nodes: Vec<Bsp2dNode>,
    pub surfaces: Vec<CollisionSurface>, pub edges: Vec<CollisionEdge>, pub vertices: Vec<RealPoint3d> }
impl CollisionBspModel {
    pub fn from_structure_bsp(root: TagStruct<'_>, game: GameId) -> Result<Self, CollisionError>; // CE/H2 inline; gen3 resource interface: collision bsp[0] else large collision bsp[0]
    pub fn from_instance_definition(def: TagStruct<'_>, game: GameId) -> Result<Self, CollisionError>;
    pub fn bsp3d_test_point(&self, p: RealPoint3d) -> Option<u32>;
    pub fn test_vector(&self, p: RealPoint3d, v: RealVector3d, max_t: f32, f: CollisionTestFlags) -> Option<BspHit>; // {t, point, plane, surface, leaf}
}
pub struct LevelCollision { /* per BSP: model, leaf->cluster, instances (transform, definition model) */ }
impl LevelCollision {
    pub fn test_vector(&self, active: BspMask, p: RealPoint3d, v: RealVector3d, f: CollisionTestFlags) -> Option<LevelHit>; // {bsp, instance: Option<u16>, surface, t, point, normal}
}
impl LeafLocator for LevelCollision {}  impl BspPointQuery for LevelCollision {}
```

Generated vs raw: planes, leaves, surfaces, edges and vertices through generated types (`CollisionBsp*`, `LargeLeavesBlock`, `Bsp3dKdSupdernodesBlock`). Packed nodes through `collision_codec::unpack_node3d`/`unpack_child24`. CE's ray rule is transcribed in 3-ce-carryover C.1 and 5-ce §C.1.

**E-D Visibility** (`visibility/*`, `structures/structure_seams.rs`, `structures/cluster_partitions.rs`, `scenario/scenario_pvs.rs`):

```rust
pub struct PortalGraph { pub bsps: Vec<BspPortals>, pub seams: SeamMap, pub audio: AudioClusters, pub doors: Vec<DoorPortals> }
pub struct Portal { pub back: u16, pub front: u16, pub plane: RealPlane3d, pub vertices: Vec<RealPoint3d>,
                    pub flags: PortalFlags /* one_way, door, no_way, one_way_reversed */, pub centroid: RealPoint3d, pub radius: f32 }
pub fn portal_graph_build(family: LevelFamily, bsps: &[(BspIndex, TagStruct<'_>, &[RealPlane3d])],
                          scenario: &ScenarioModel, zone_set: ZoneSetIndex, seams: Option<&TagFile>) -> PortalGraph;
pub struct VisibilityProjection { pub position: RealPoint3d, pub forward: RealVector3d, pub up: RealVector3d,
                                  pub tan_half: [f32; 2], pub z_near: f32, pub z_far: Option<f32> }
pub struct PortalActivity(Vec<u32>);
impl PortalActivity { pub fn all_open(g: &PortalGraph) -> Self;
    pub fn from_devices(g: &PortalGraph, position: &dyn Fn(u32 /*device id*/) -> f32, machines: &[MachineSphere]) -> Self; }
pub struct CameraClusterState { pub last: Option<ClusterReference> }
pub fn starting_cluster(loc: &dyn LeafLocator, g: &PortalGraph, active: BspMask, eye: RealPoint3d,
                        st: &mut CameraClusterState) -> Option<ClusterReference>;  // CE/H2: None before any leaf
pub struct VisibilityRegion { pub clusters: Vec<VisibleCluster>, pub volumes: Vec<VisibilityVolume>, pub overflowed: bool }
pub fn visibility_build_region(g: &PortalGraph, rules: &VisibilityRules, proj: &VisibilityProjection,
                               start: ClusterReference, act: &PortalActivity) -> VisibilityRegion;
pub enum SphereTest { Outside, Partial, Inside }
pub fn visibility_volume_test_sphere(v: &VisibilityVolume, c: RealPoint3d, r: f32) -> SphereTest;
pub fn structure_clusters_in_sphere(g: &PortalGraph, start: ClusterReference, c: RealPoint3d, r: f32, max: usize) -> Vec<ClusterReference>;
pub fn instance_fade(px_diameter: f32, bsp_default: (i16, i16), own: (i16, i16)) -> f32;  // 36/30 px engine default
pub fn scenario_zone_set_pvs_repair(m: &ScenarioModel, zs: ZoneSetIndex, g: &PortalGraph) -> RepairedPvs; // audio arrays, attached sky
pub struct VisibilityRules { pub family: LevelFamily, pub limits: TraversalLimits, pub seams: SeamMode /* CopyToMatched | RootCluster */,
                             pub audio: bool, pub instance_volume_planes: u8 /* 6 or 4 (Reach) */ }
```

Limits per family (from round 4):

| Family | Working portals | Clusters | Volumes | Other |
|---|---|---|---|---|
| H3/ODST | 256 | 128 | 512 | audio clusters on |
| Reach | 256 | 75 | 256 | — |
| H2 | 1,024 stack | 128 | 512 | 64 points per polygon |
| CE | — | — | — | depth-first walk with the PVS pre-test |

**What each engine piece is tested against** (kit-gated, all `--release`):

| Piece | Gate (each with a disagreeing case) |
|---|---|
| Scenario merge | Placement and type counts after merge for `040_voi`, `h100`, `07a`, `m50`, `a10`, `m60_rescue`, printed beside the 02-census numbers. Any difference must be explained (census may have counted the inline copy). ODST `h100`: 266 of 3,934 automatic, 7 of 1,618 scenery. Reach `20_sword_slayer`: 159 of 389 game-mode-hidden. H3: 0 of 535 squads. Every remapped index lands in range |
| Zone sets | Sapien selection: `040_voi` → zone set 0 "intro" (BSP 000 only); single-set MP maps → their set; CE/H2 → BSP 0. A scenario with no valid set gets one set per BSP |
| Structure | `040_voi`: 6,573 instances of 1,000 definitions, 15,408 parts. Lbsp copy chosen where checksums match (count per kit). Every part's material index is in range. Per-vertex blocks are 15 halves a vertex. `StoredBitmap.bytes.len()` equals the format's computed surface size. H2: 38,491 sbsp and 41,832 lightmap parts are all lists. CE: lightmap vertex stream present for every material |
| Collision | Gen3 node 0 of `040_voi` BSP 000 decodes to plane 3740, back 1, front 6874. For every portal of every BSP in every kit, a point 0.05 behind and 0.05 in front of its centroid locates to its back and front clusters (catches all three layouts). `s3d_avalanche` exercises the large layout. CE rays agree with the Python port's 1,860 kit hits. A ray down from each placement hits structure |
| Visibility | For random cameras at leaf centres, the visible set is a subset of the stored PVS row (doors open) on `040_voi`, where checksums match. A camera in front of every portal reaches the far cluster. PVS repair reproduces stored audio arrays on `040_voi` and rebuilds them for `guardian`, `s3d_edge` and `s3d_avalanche`. Door mapping populated on `040_voi`. CE walk respects the PVS |

---

## 2. Baboon: the new renderer (built behind `wgpu-preview`, since removed)

### 2.1 Module tree (new; the GL preview is not edited beyond three cfg'd dispatch lines)

`src/app/model_preview/mod.rs` gains one line (P0): `#[cfg(feature = "wgpu-preview")] mod next;`. Putting it inside `model_preview` lets it reuse `pub(in crate::app::model_preview)` items (material resolve, harness kit helpers, translators) without widening them. The name avoids `wgpu` (it would shadow the crate).

```
src/app/model_preview/next/
  mod.rs                       P0 (frozen exports)
  gpu/      mod.rs P0; device.rs targets.rs texture.rs sampler.rs buffer.rs pipeline.rs readback.rs errors.rs      → B-1
  harness/  mod.rs P0 (cfg test); device.rs shot.rs gates.rs synthetic.rs                                       → B-1
  scene/    mod.rs P0; mesh.rs instance.rs object.rs material.rs constants.rs bounds.rs cull.rs                 → B-2
  stages/   mod.rs P0; desc.rs executor.rs plain.rs sort.rs                                                     → B-2
  cache/    mod.rs P0; textures.rs meshes.rs shaders.rs budget.rs                                               → B-2
  camera/   mod.rs P0; free.rs orbit.rs projection.rs                                                           → B-2
  host/     mod.rs P0; egui.rs viewport.rs panel.rs state.rs                                                    → B-4
  level/    mod.rs P0; provider.rs load.rs scene_build.rs debug_frame.rs picking.rs                             → B-4 stage 2
src/core/shader_interface.rs   P0 (frozen binding convention and interface types)                                → filled by B-3, read by B-2
```

### 2.2 wgpu toolkit (B-1)

```rust
pub struct Gpu { pub device: Arc<wgpu::Device>, pub queue: Arc<wgpu::Queue>, pub info: wgpu::AdapterInfo,
                 pub features: wgpu::Features, pub limits: wgpu::Limits }
impl Gpu {
    pub const WANTED: wgpu::Features = /* TEXTURE_COMPRESSION_BC | POLYGON_MODE_LINE | DEPTH32FLOAT_STENCIL8 | RG11B10UFLOAT_RENDERABLE
        | FLOAT32_FILTERABLE | TIMESTAMP_QUERY | DEPTH_CLIP_CONTROL | INDIRECT_FIRST_INSTANCE | TEXTURE_FORMAT_16BIT_NORM */;
    pub fn windowless() -> Result<Gpu, GpuError>;                      // compatible_surface: None
    pub fn from_render_state(rs: &egui_wgpu::RenderState) -> Gpu;
    pub fn device_descriptor(adapter: &wgpu::Adapter) -> wgpu::DeviceDescriptor<'static>; // WANTED & adapter; limits = adapter's
}
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32FloatStencil8;  // not Depth24Plus (finding 13)
pub const DEPTH_CLEAR: f32 = 0.0; pub const DEPTH_COMPARE: wgpu::CompareFunction = wgpu::CompareFunction::GreaterEqual; // reversed
pub struct SceneTargets { pub size: [u32; 2], pub hdr: GpuTexture /* Rgba16Float */, pub depth: GpuTexture, pub ldr: GpuTexture /* Rgba8Unorm, sRGB-encoded in last pass */ }
pub struct TargetPool { /* keyed by size and format, keeps 3 sizes as today */ }
pub struct TextureUpload<'a> { pub format: blam_tags::bitmap::BitmapFormat, pub kind: TextureKind /* D2 | D2Array(n) | Cube | D3(depth) */,
    pub width: u32, pub height: u32, pub mips: u32, pub srgb: bool, pub order: SubresourceOrder, pub bytes: &'a [u8] }
pub fn upload_texture(gpu: &Gpu, up: &TextureUpload<'_>) -> Result<GpuTexture, UploadError>;
    // BC1–BC7 native; odd BC sizes padded to 4 or CPU-decoded (finding 12); formats with no GPU twin -> decode_to_rgba8
pub struct SamplerState { pub address: [wgpu::AddressMode; 3], pub filter: Filter, pub anisotropy: u16, pub border: Option<[f32; 4]> }
pub struct SamplerCache { /* by state */ }   // fn get(&mut self, &Gpu, SamplerState) -> Arc<wgpu::Sampler>
pub struct FrameUniforms { /* one ring buffer, one write_buffer a frame, 256-byte aligned dynamic offsets (finding 18) */ }
impl FrameUniforms { pub fn push(&mut self, bytes: &[u8]) -> u32; pub fn flush(&mut self, gpu: &Gpu); }
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PipelineKey { pub vertex: ShaderId, pub fragment: Option<ShaderId>, pub layout: VertexLayoutId, pub targets: TargetSetId, pub state: PassState }
#[derive(Clone, PartialEq, Eq, Hash)]
pub struct PassState { pub blend: [BlendKey; 4], pub depth_write: bool, pub depth_compare: CompareKey, pub stencil: StencilKey,
                       pub cull: CullKey, pub bias: DepthBiasKey, pub polygon: PolygonKey, pub write_mask: [u8; 4] }
pub struct PipelineCache { /* N worker threads (default 8), channel of requests */ }
impl PipelineCache { pub fn new(gpu: &Gpu, threads: usize) -> Self;
    pub fn get_or_request(&self, key: &PipelineKey, build: impl FnOnce() -> PipelineDesc + Send + 'static) -> PipelineState; // Ready(Arc<RenderPipeline>) | Pending | Failed(String)
    pub fn pending(&self) -> usize; }
pub fn read_back_rgba8(gpu: &Gpu, tex: &GpuTexture) -> Vec<u8>;     pub fn read_back_rgba16f(gpu: &Gpu, tex: &GpuTexture) -> Vec<u16>;
pub fn with_error_scope<T>(gpu: &Gpu, f: impl FnOnce() -> T) -> Result<T, wgpu::Error>;  // validation errors abort inside winit (finding 20)
```

Clip space follows OpenGL (the proof's two appended lines plus `FrontFace::Cw`, finding 7), so the Phase 2 oracle comparison holds.

### 2.3 Scene, stages, caches, camera (B-2)

```rust
pub struct Scene { pub meshes: Vec<MeshEntry>, pub instances: Vec<Instance>, pub objects: Vec<ObjectInstance>,
                   pub materials: Vec<MaterialEntry>, pub constants: ConstantSets, pub bounds: Aabb }
pub struct MeshDesc { pub layout: VertexLayout, pub vertices: Arc<[u8]>, pub indices: Arc<[u32]>, pub parts: Vec<MeshPart>,
                      pub streams: Vec<StreamDesc> /* lightmap UV, per-vertex probe, PRT */, pub bounds: Aabb }
pub struct MeshPart { pub index_start: u32, pub index_count: u32, pub material: MaterialId, pub kind: PartKind, pub sort: Option<SortPoint> }
pub struct Instance { pub mesh: MeshId, pub transform: [f32; 12], pub lighting: InstanceLighting /* None | PerPixel{bsp} | PerVertex{bsp, offset} | Probe(u32) | Prt */,
    pub cubemap: Option<u16>, pub fade: FadeRange, pub cluster: Option<(u8, u16)>, pub tags: DrawableTags /* STRUCTURE|INSTANCE|SKY|OBJECT|DECAL|WATER|DECORATOR */,
    pub pick: PickId }
pub struct ObjectInstance { pub model: ModelId, pub transform: [f32; 12], pub pose: Option<PoseId>, pub regions: RegionMask,
    pub change_colors: [[f32; 3]; 4], pub functions: FunctionSlot, pub lighting: ObjectLighting, pub attachments: Vec<ObjectId>, pub pick: PickId }
pub struct ConstantSets { pub view: ViewConstants, pub bsps: Vec<BspConstants>, pub clusters: Vec<ClusterConstants>,
                          pub instances: Vec<InstanceConstants>, pub objects: Vec<ObjectConstants> }
pub trait MaterialPasses: Send + Sync {          // implemented per game in Phase 2; Phase 1: `PlainMaterial`
    fn pass(&self, entry: EntryName, vertex: VertexKind) -> Option<PassRef>;   // shader pair + interface + state
}
pub struct StageDesc { pub name: &'static str, pub kind: StageKind /* Draw | FullScreen(ShaderId) | Copy{from,to} | Clear */,
    pub targets: TargetSet, pub clear: Option<ClearValues>, pub select: Select { pub tags: DrawableTags, pub pass: PassFilter },
    pub entry: EntryName, pub order: DrawOrder /* StateSorted | BackToFront | FrontToBack */, pub state_override: Option<PassState> }
pub struct FrameDesc { pub targets: Vec<TargetDesc>, pub stages: Vec<StageDesc> }
pub struct VisibleSet { pub instances: Vec<(u32, f32 /*fade*/)>, pub objects: Vec<u32> }
pub fn cull(scene: &Scene, view: &View, region: Option<&VisibilityRegionView>) -> VisibleSet; // frustum + distance + cluster volumes
pub fn run_frame(gpu: &Gpu, frame: &FrameDesc, scene: &Scene, vis: &VisibleSet, caches: &mut ResourceCaches,
                 view: &View, enc: &mut wgpu::CommandEncoder, out: &SceneTargets) -> FrameStats;
pub struct ResourceCaches { pub textures: TextureCache, pub meshes: MeshCache, pub shaders: ShaderCache, pub pipelines: PipelineCache,
                            pub samplers: SamplerCache, pub budget: Budget }   // shared above any one preview (an Arc<Mutex<..>> in host state)
pub struct Budget { pub limit_bytes: u64 }    // LRU eviction of unreferenced textures and meshes
pub struct FreeCamera { pub position: RealPoint3d, pub yaw: f32, pub pitch: f32, pub fov_y: f32, pub speed: f32 }
pub fn reversed_infinite_projection(fov_y: f32, aspect: f32, near: f32) -> [[f32; 4]; 4];   // keeps GL clip orientation
```

Draws are instanced by `(mesh, part, material)` within a stage. Per-draw constants come through `FrameUniforms` dynamic offsets, and instance transforms through one storage buffer indexed by `instance_index` (finding 16: `int()`, mind `first_instance`). `stages/plain.rs` is the Phase 1 frame, which needs no game shader: depth prepass, then unlit colour (by material, cluster, instance or lightmap UV checker), then a wireframe overlay and an sRGB encode.

### 2.4 Headless harness with pixel gates (B-1)

- `harness/device.rs`: a windowless `Gpu`, one per test thread or shared. Device creation takes 13–17 ms the first time and under 1 ms after.
- `harness/shot.rs`: `shoot(scene, frame, view, size) -> Shot { ldr: Vec<u8>, hdr: Vec<u16>, stats }`.
- `harness/gates.rs`: `assert_close(a, b, tol: f32, max_diff_px: usize)`. Golden hashes are kept **per adapter** (`info.name` + backend) under `src/app/model_preview/next/harness/goldens/<adapter>.json`; an unknown adapter records and skips.
- `harness/synthetic.rs`: scenes that test the toolkit itself:
  - reversed depth resolving 0.002 at 10,000 units;
  - BC1–BC7 uploads, arrays and cubes;
  - 200,000 instances in one draw;
  - equal-depth multipass with `invariant gl_Position`, plus a case without it that must fail;
  - more than 16 textures a stage, 16 samplers;
  - read-back determinism over 12 repeats.
- The GL oracle stays as it is: `harness/shot.rs::shoot` on CGL/WGL keeps working in the same test binary. Phase 2's object gates call both.

### 2.5 Hosting in egui (B-4)

- *Now:* eframe runs wgpu only (`startup.rs::native_options`), `on_exit` takes no GL context, and the app shots and the snapshot go through wgpu. What follows is the design as it was.
- **One eframe backend per run, with both compiled in.** `eframe` features `["glow", "wgpu"]` under the feature. `startup.rs` chooses `Renderer::Wgpu` when `BABOON_RENDERER=wgpu` (default stays Glow, so the feature build remains fully usable). It then sets `depth_buffer: 0` and `wgpu_options` with `Gpu::device_descriptor` and `AutoVsync`, `desired_maximum_frame_latency: Some(1)`.
- **The three GL uses:**
  - `on_exit` keeps its glow signature while glow is compiled; it becomes `fn on_exit(&mut self)` at the switch.
  - `tests/shots.rs` gains a cfg'd wgpu branch (windowless `RenderState::create(.., None, ..)`, `tessellate`, `Renderer::update_buffers`, read-back).
  - The fork's glow patch stays until the switch.
- **Route A for the live view.** An `egui_wgpu::CallbackTrait` whose `prepare` renders into its own targets (HDR, depth, then tone map to LDR) on egui's encoder, and whose `paint` draws one textured triangle. Its targets are its own, so it is not coupled to egui's depth or sample count. The last shader branches on `target_format.is_srgb()`. Renderer state lives in `CallbackResources`.
- **Route B for snapshots** (registered native texture).
- **Dispatch points (owned by B-4):**
  - `src/app/mod.rs` near line 258 stashes `cc.wgpu_render_state` in `next::host::install`.
  - `src/app/model_preview/panel/layout.rs`: an early cfg'd branch in `draw_model_preview_panel`. When the host is installed, it calls `next::host::draw_panel`. That skips the GL load job and the GL viewport, so no GL callback is ever queued under wgpu.
  - Per-tab state for the new renderer lives in egui memory (`ctx.data_mut`) keyed by tag, so `state.rs` is untouched.
- **Under wgpu, before Phase 2,** a non-scenario tab shows a "not on the new renderer yet" note.

### 2.6 Consuming the engine branch

*Now:* the dependencies below are unconditional, the `[features]` table is gone, and wgpu reads `default-features = false, features = ["dx12", "glsl", "metal", "parking_lot", "static-dxc", "std", "vulkan", "wgsl"]`.

The P0 change to `Cargo.toml` (as it was):

```toml
[features]
wgpu-preview = ["dep:wgpu", "eframe/wgpu", "dep:blam-sim", "dep:blam-tags-definitions"]

[dependencies]
wgpu = { version = "30", optional = true, features = ["glsl"] }   # naga GLSL front end, as the proof used
blam-sim = { path = "/Users/camden/Source/blam-tags-objsim/blam-sim", optional = true }
blam-tags-definitions = { path = "/Users/camden/Source/blam-tags-objsim/blam-tags-definitions", optional = true }

[patch."https://github.com/camden-smallwood/blam-tags"]
blam-tags = { path = "/Users/camden/Source/blam-tags-objsim/blam-tags" }
```

- The paths are absolute, so every Baboon worktree reads the one engine integration worktree.
- `blam-sim`'s own `blam-tags = { path = "../blam-tags" }` then resolves to the same package as the patched one.
- The git source is already in `~/.cargo/git`.
- CI would break on these paths; that is acceptable under decision 10 (no PR until the switch).
- The level loader's `TagProvider` adapter (`next/level/provider.rs`) reads through Baboon's own `TagSource`/`TagReader`, so unsaved edits and other source kinds work. It passes Baboon's bundled definitions root (`crate::core::bundled::locate_definitions_root()`) to `TagCache`.

---

## 3. Shader emitter back end (B-3)

A second back end chosen per call. **GL output must stay byte-identical.** The gate is `BABOON_SHADER_DUMP` hashes before and after, plus G-px, G-gl and G-calls unchanged.

| File | Change |
|---|---|
| `src/core/hlsl/emit.rs` | `TranslateOptions` gains `backend: Backend` (`Gl410` default, `Wgpu450`). Under `Wgpu450`: `#version 450`; loose uniforms gathered into one `layout(std140, set = 0, binding = 0) uniform Params`; scalar and vec2 arrays widened to `vec4` arrays and reads rewritten (finding 1); `bool` → `uint`; `layout(location = N)` on attributes (fixed semantic table) and varyings (by semantic, so both stages agree); split `texture2D`/`sampler` with `sampler2D(t, s)` at use sites and sampler pairs passed through function parameters (`emit.rs:1038-1057`, `:1972-2215`); `StructuredBuffer`/`ByteAddressBuffer` → a read-only storage buffer in place of `usamplerBuffer`; `invariant gl_Position;` on every vertex stage (finding 3); array layer `floor(z + 0.5)` (finding 2); a `return` on every path (23 refusals); unassigned inputs zero-initialised (138 H4 stages); the `TEXCOORDn_centroid` semantic split into `centroid` + `TEXCOORDn` (15 refusals). The last three go in both back ends only if the GL dump is unchanged; otherwise `Wgpu450` only. `Translated` gains `interface: Option<WgpuInterface>` |
| `src/core/hlsl/wgpu.rs` (new) | std140 layout computation, the semantic → location table, sampler-slot assignment |
| `src/core/shader_translate/{ce.rs, h2.rs, mod.rs}` | New `translate_fx_for(target, …)` and `h2::translate_for(target, …)`. The old names wrap them with `Gl330`, so **no GL caller changes**. Pixel stages only (CE/H2 vertex stages are hand-written in `dx9/stage/shaders/`; their wgpu variants come with Phase 6/7) |
| `src/core/shader_interface.rs` (P0) | The frozen convention: group 0 = the pass's uniform block (dynamic offset); group 1 = textures at `2i`, samplers at `2i+1` (shared by state, at most 16); group 2 = storage buffers; group 3 = per-draw instance buffer. `pub struct WgpuInterface { block: Option<UniformBlock{size, members: Vec<UniformMember{name, ty, offset, stride, count}>}>, textures: Vec<TextureBinding{name, kind, binding, sampler_slot}>, samplers: Vec<SamplerBinding>, buffers: Vec<StorageBinding>, attributes: Vec<Attribute{semantic, location, ty}>, varyings: Vec<Varying{semantic, location, ty, interpolation}> }` |

`gen3/shaders/pass.rs` keeps its GL string patches untouched. The wgpu equivalents (node palette, widened varyings, binormal and shadow-mask patches) are re-expressed on the `WgpuInterface` in Phase 2's game pass assembly, not by editing GL files.

**B-3 done:**
- Every pass the existing sweeps reach (`harness/sweeps.rs`: H3, ODST, Reach every template × entry × {rigid, skinned}; H4 equivalents), and all 367 dumped sources, translate with `Wgpu450` and pass naga validation (`naga` as a dev-dependency, already in the lock).
- After B-1 merges, they also become pipelines on the windowless device.
- The GL dump hashes are identical.

---

## 4. The package split

Repos and worktrees:
- **Engine.** Integration worktree `/Users/camden/Source/blam-tags-objsim` (branch `scenario-preview`). Package worktrees `git -C /Users/camden/Source/blam-tags worktree add /Users/camden/Source/blam-tags-wt/<pkg> -b sp/<pkg> scenario-preview`. About 2–3 GB of target each.
- **Baboon.** Integration `/Users/camden/Source/Baboon-local` (branch `scenario-preview`). Package worktrees `/Users/camden/Source/Baboon-wt-<pkg>` on branches `sp/<pkg>`. **At most 4 at once.** Each is release-only, native target only, its own `target/`, roughly 10–14 GB with the feature (the 26 GB figure includes debug, doc and two cross targets).
- Commits stay on package branches. Merges into `scenario-preview` happen on the owner's word (decision 10).

### P0 Scaffold (lead, serial, before anything else; about half a day)

- **Engine:**
  - `blam-sim/src/lib.rs`: add `pub mod scenario; structures; visibility; geometry; bitmaps;`, and amend the "reads only through generated definitions" rule.
  - Every `mod.rs` with its submodule list, and every file in §1.2 created with a doc comment and frozen signatures (`todo!()` bodies) for the cross-package items.
  - `scenario/scenario_constants.rs`, `structures/structure_bsp_constants.rs`, the traits in `physics/collisions.rs`, and `tag_files/mod.rs` (`TagProvider`, `KitFolder`, `decode_block`, `decode_struct_at`, `with_provider`, `forget`).
  - Kit gating through `blam_tags::test_kits::kit_tags`.
- **Baboon:**
  - `Cargo.toml` (feature, dependencies, patch); `src/app/model_preview/mod.rs` (one line); `next/**/mod.rs`; stub files with the frozen type and function signatures of §2.2–2.3 (`Gpu`, `GpuTexture`, `TextureUpload`, `PipelineKey`, `PassState`, `SceneTargets`, the scene ids, `StageDesc`, `FrameDesc`).
  - `src/core/shader_interface.rs`.
- **Done when:** both repos build in release with and without the feature, clippy is clean, existing suites pass.

### Shared files and their single owners

| File | Owner (only editor) | Others |
|---|---|---|
| Baboon `Cargo.toml`, `Cargo.lock` | P0 (later changes go through the lead) | none |
| `src/app/model_preview/mod.rs`, `next/mod.rs`, every `next/*/mod.rs` | P0 | none |
| `src/core/shader_interface.rs` | P0 (types), B-3 (fills) | B-2 reads |
| `src/app/mod.rs`, `src/app/shell/startup.rs`, `src/app/shell/frame/mod.rs`, `src/app/tests/shots.rs`, `src/app/model_preview/panel/layout.rs` | B-4 | none |
| `src/core/hlsl/*`, `src/core/shader_translate/*` | B-3 | none |
| engine `blam-sim/src/lib.rs`, every `blam-sim/src/*/mod.rs`, `tag_files/mod.rs`, `*_constants.rs` | P0 | none |
| engine `physics/collisions.rs` | P0 (traits), E-C (body) | E-A and E-D use the traits |

### The eight packages

**E-A Scenario model, merges, zone sets, placements** (engine, `sp/e-a-scenario`)
- Owns: `scenario/{scenario.rs, scenario_resources.rs, scenario_children_halo1.rs, scenario_children_halo4.rs, structure_meta_halo4.rs, scenario_zone_sets.rs, scenario_sky.rs}`, `objects/object_placement.rs`, `blam-sim/tests/scenario_*.rs`. Stage 2: `scenario/scenario_zone_state.rs`, `blam-sim/tests/level_load.rs`.
- Exposes: `ScenarioModel`, `scenario_load`, `scenario_postprocess_zone_sets`, `sapien_initial_selection`, `active_bsps`, `objects_create_from_scenario`; stage 2 `Level`, `level_load`.
- Consumes: the P0 traits. Stage 2 consumes E-B, E-C and E-D.
- Done: the scenario and zone-set gates of §1.3 on all six kits; `cargo test --release -p blam-sim`; `cargo clippy --release --workspace --all-targets -- -D warnings`. Stage 2: `level_load` for zone set 0 of one level per game, timing and peak memory printed (Phase 0 item 2).

**E-B Structure and lightmap readers** (engine, `sp/e-b-structures`)
- Owns: `structures/{structures.rs, structures_halo1.rs, structures_halo2.rs}`, `geometry/{geometry_definitions.rs, geometry_definitions_halo1.rs, geometry_definitions_halo2.rs, lightprobe_definitions.rs}`, `scenario/scenario_lightmap.rs`, `bitmaps/bitmap_stored.rs`, `tests/structures_*.rs`.
- Exposes: the §1.3 E-B signatures.
- Consumes: only P0, generated types, and `blam_tags::{render_model, bitmap}`.
- Done: the structure gates; per-kit census printout; no BSP decoded whole through generated types (peak memory per BSP printed).

**E-C Collision queries** (engine, `sp/e-c-collision`)
- Owns: `physics/{bsp3d.rs, bsp2d.rs, collision_bsp.rs, collision_instanced_geometry.rs, collisions.rs (body)}`, `tests/collision_*.rs`.
- Exposes: `CollisionBspModel`, `LevelCollision`, the impls of `LeafLocator` and `BspPointQuery`.
- Consumes: P0 and generated types. Needs leaf→cluster: a test helper decodes `leaves` itself; the production wiring happens in E-A stage 2.
- Done: the collision gates on all three layouts. The two held engine failures (large collision BSP, Docks and ghosttown) are triaged, not hidden.

**E-D Visibility** (engine, `sp/e-d-visibility`)
- Owns: `visibility/*` (all five files), `structures/{structure_seams.rs, cluster_partitions.rs}`, `scenario/scenario_pvs.rs`, `tests/visibility_*.rs`.
- Exposes: the §1.3 E-D signatures.
- Consumes: `LeafLocator` (the P0 trait). Collision planes are passed in as `&[RealPlane3d]`; tests decode `PlanesBlock` until E-C merges, then switch to `CollisionBspModel`.
- Done: the visibility gates; per-family limits table tests; door-closed case on `040_voi`; the CE PVS case.

**B-1 wgpu toolkit and headless harness** (Baboon, `/Users/camden/Source/Baboon-wt-b1`)
- Owns: `next/gpu/*`, `next/harness/*` (except the `mod.rs` files).
- Exposes: §2.2.
- Consumes: P0 only.
- Done: the synthetic gates of §2.4 on Metal with goldens recorded; `cargo build --release` and `cargo build --release --features wgpu-preview`; `cargo test --release --features wgpu-preview next::`; clippy `-D warnings` both ways.

**B-2 Scene, stages as data, caches, free camera** (Baboon, `/Users/camden/Source/Baboon-wt-b2`)
- Owns: `next/scene/*`, `next/stages/*`, `next/cache/*`, `next/camera/*`.
- Exposes: §2.3.
- Consumes: B-1's frozen signatures (CPU tests until B-1 merges, then rebases for GPU tests) and `shader_interface.rs`.
- Done:
  - CPU tests: sort order (sort layer, then distance), cull against frustum and volumes, budget eviction, pipeline-key equality.
  - GPU tests after the B-1 rebase: a 10,000-instance synthetic scene under `stages/plain.rs` matches its golden; a stage list reorder changes the picture as specified; with a 10% texture budget the scene still draws with evictions counted.
  - Release builds both ways.

**B-3 Shader back end** (Baboon, `/Users/camden/Source/Baboon-wt-b3`)
- Owns: `src/core/hlsl/{emit.rs, wgpu.rs}`, `src/core/shader_translate/*`, and the `wgpu`-named tests beside them.
- Exposes: `Backend`, `TranslateOptions.backend`, `Translated.interface`, `translate_fx_for`, `h2::translate_for`.
- Consumes: `shader_interface.rs`.
- Done: §3's gate (GL dump identical; every swept pass validates in naga, and becomes a pipeline after B-1 merges); release builds both ways; existing 1,316 model-preview tests pass.

**B-4 App host, then level view** (Baboon, `/Users/camden/Source/Baboon-wt-b4`)
- Owns: `next/host/*`, `next/level/*` (stage 2), `src/app/mod.rs`, `src/app/shell/startup.rs`, `src/app/shell/frame/mod.rs`, `src/app/tests/shots.rs`, `src/app/model_preview/panel/layout.rs` (the dispatch only).
- Exposes: `next::host::{install, active, draw_panel}`. Stage 2: `next::level::{load_level_job, build_scene(&Level) -> Scene, debug_frame() -> FrameDesc, pick(..) -> Picked}`.
- Consumes: stage 1 needs B-1. Stage 2 needs B-2, E-A stage 2, E-B, E-C and E-D merged.
- Done, stage 1: `BABOON_RENDERER=wgpu` starts the app, the panel shows a synthetic scene in route A, the whole-app wgpu shot test passes, and the default (Glow) feature build and the default build are unchanged.
- Done, stage 2:
  - Opening a scenario of each game draws zone set 0 (BSP 0 for CE and H2) from the engine readers: per-part flat colour, lightmap-UV checker, or cluster colour.
  - Free camera; visible clusters from the portal walk, with a toggle for all clusters; a zone-set or BSP picker card; picking names cluster, instance and part.
  - Headless gates: `guardian`, `040_voi` intro, `a10` BSP 0 and `07a` BSP 0 shots against per-adapter goldens, plus a moved-camera case that must differ.

### Dependencies and merge order

```
P0 ─┬─ E-A(1) ─────────────┐
    ├─ E-B ────────────────┤
    ├─ E-C ──┬─ E-D ───────┼─ E-A(2) ──┐
    │        └─────────────┘           │
    ├─ B-1 ──┬─ B-2 ───────────────────┼─ B-4(2)
    │        └─ B-4(1) ────────────────┘
    └─ B-3 (pipeline check after B-1)
```

- **Start together:** E-A(1), E-B, E-C, E-D, B-1, B-3, B-4(1) once B-1's stubs exist (P0), and B-2 (CPU part). That is four Baboon worktrees (B-1, B-2, B-3, B-4) and four engine worktrees.
- **Merge order:** P0 → E-C → E-B → E-A(1) → E-D → B-1 → B-3 → B-2 → B-4(1) → E-A(2) → B-4(2).
- **Rebase rules:**
  - Engine merges are additive.
  - Baboon worktrees see engine changes live through the absolute path, so engine merges happen only at the points above.
  - After B-1 merges, B-2 and B-3 rebase to add their GPU gates.

---

## 5. Phase 2: Halo 3 level (follow-on packages, lower detail)

| Package | Repo, owns | Interface | Done | Depends |
|---|---|---|---|---|
| **E-F H3 builders I** | engine: `render/camera_fx_settings.rs` (cfxs postprocess, T `0x140C711E0`), `sky_atm/atmosphere.rs` (skya β vectors, T `0x140A86270`), `structures/structure_cluster_palettes.rs` (cluster palette copy or nearest centroid, T `0x140938200`), `cubemaps/cubemap.rs` (cluster cubemap lists, T `0x140AB84B0`), small fills | `fn …_postprocess(&mut T)`, `fn cluster_palettes(&ScenarioModel, &StructureBspModel) -> ClusterPalettes` | each against tool's rule on `040_voi`, `guardian` (stale), with a mismatching control | Phase 1 engine |
| **E-G H3 builders II** (collision-based) | engine: BSP attachment flags and sky `active on bsps` in `objects/object_placement.rs`; `geometry/geometry_sampling.rs` (surface → triangle → UV → texel → SH plus bounce); `render/render_objects_static_lighting.rs` (object probe order ending in the sky probe); `structures/structure_runtime_decals.rs` (origin + 0.1 × up, mesh walk); `decorators/decorator_bake.rs` (groups, 16-byte instances, the eight corrections, 10-ray light) | `fn object_lighting(&Level, &CreatedObject) -> Sh9Light`, `fn runtime_decals(&Level) -> Vec<DecalMesh>`, `fn decorator_bake(&Level) -> DecoratorGroups` | against data: stored probes reproduce; decorator bytes as in 2-h3 §5.5 | E-F, E-C |
| **S-2 H3 shader generation** | Baboon `src/core/hlsl` plus new `next/games/halo3/shaders.rs`: `world`/`rigid` vertex types; `albedo`, `static_per_pixel`, `static_per_vertex`, `static_sh`, `static_prt_*` on structure; water `static_per_vertex` on `water`; decal on world; explicit patchy fog, shadow apply, decorators, lens flare; `stipple` left for ODST | `fn halo3_passes(definition, options, entry, VertexKind) -> PassRef` | every level entry of `040_voi`'s 571 shaders becomes a pipeline; count of distinct pairs printed (Phase 0 item 2) | B-3 |
| **B-5 H3 objects on wgpu** | Baboon `next/games/halo3/{materials.rs, object_frame.rs}` | `impl MaterialPasses for Halo3Material`; the object frame as `FrameDesc` | PIXEL_SET H3 objects match the GL oracle within tolerance (86–96% of pixels within 1e-3, the rest counted) | B-2, S-2 |
| **B-6 H3 level frame** | Baboon `next/games/halo3/{level_frame.rs, lightmaps.rs, sky.rs, camera_fx.rs, atmosphere.rs}` | the 0–8 stage table of the digest's §2 as data | structure under sky probe, then lightmaps (BC3 arrays, per-vertex storage buffer, probes, PRT), sky, exposure and bloom, per-vertex fog; shots per adapter plus visual check against Sapien | B-5, E-F |
| **B-7 Placements and lighting** | Baboon `next/games/halo3/{objects.rs, shadows.rs, lights.rs, cubemaps.rs, flares.rs}` | `Level.objects` → `ObjectInstance`; flare occlusion by resolve pass | placements with membership, variants and devices at rest; per-caster shadows; simple and expensive lights | B-6, E-G |
| **B-8 Remaining layers** | Baboon `next/games/halo3/{water.rs, decals.rs, decorators.rs, transparents.rs, effects.rs}` | — | water, decals, decorators, structure transparents, patchy fog, effect scenery, weather, flocks (seeded) | B-7, E-G |

Order: E-F, S-2 and B-5 in parallel; then B-6 and E-G; then B-7; then B-8. That is at most four Baboon worktrees again.

---

## 6. Risks

- **Compile time.** The feature adds wgpu (with Metal, DX12 and Vulkan HALs), naga's GLSL front end, `blam-sim`, and `blam-tags-definitions`, whose 13,419-line generated module expands through proc macros. Its build script reruns on any change under its `src/` or `definitions/`. Measure a clean release build with the feature in P0. If it is heavy, keep `blam-tags-definitions` changes out of package branches; only E-A, E-B, E-C and E-D read it.
- **Disk.** Four Baboon worktrees at about 12 GB plus four engine worktrees at about 3 GB is roughly 60 GB of the 208 GB free. Never build debug or cross targets in package worktrees. Remove a worktree's `target/` when its package merges.
- **Path dependencies.** Baboon's absolute patch path breaks CI and other machines. The definitions submodule commit exists only locally. Both are fine until the switch; both must be resolved (push the submodule commit and the engine branch, return to a git rev) before any PR.
- **`TagCache` is `!Send` and keeps every tag.** P0's `forget` and transient `read_tag` are required. Without them a level load keeps every BSP parsed (H4 `m60_rescue` is 2.45 GB of tags).
- **Generated-type decode cost.** A full `StructureBsp` decode would allocate the raw vertex blocks as structs. E-B must decode per block. Gate: peak memory per BSP printed.
- **Large collision layout.** It is unproven in the engine (two held failures). E-C's portal self-consistency gate on `s3d_avalanche` is the guard.
- **A static `Level` hides staleness.** Kit data is stale in places: H3 PVS on `guardian`/`s3d_edge`, H4 instance groups, Reach decorator BSP indices. Every reader reports "stored" against "rebuilt" so the preview can show which it used.
- **wgpu at run time.** Pipelines were created on WARP, lavapipe and Metal only; no vendor driver has been exercised. FXC refuses 4 of 679 shader sets. Ship DXC. The windowless golden sets are per adapter, so CI on hosted runners needs its own goldens.
- **Cold pipeline compiles** cost 124 ms each and block. `PipelineCache` must never be called on the UI thread, and a level shows a loading state with the pending count.
- **Kit variable semantics** differ between the repos (§0). A package that copies Baboon's helper into the engine, or the other way round, will skip silently.
- **egui under wgpu.** Validation errors inside winit callbacks abort the process. The surface is `Bgra8Unorm` in gamma space. Route A ties to egui's pass state unless the targets are our own (they are).

## 7. P0 notes (changes the scaffold made to this design)

Package agents: read this before relying on a signature above.

- **Kit gating.** `blam_tags::test_kits` was `#[cfg(test)] pub(crate)`, so no other crate could call it. blam-tags gained a `test-kits` feature that makes it `pub`; `blam-sim` enables it from `[dev-dependencies]`. Use `blam_tags::test_kits::{kit_tags, definitions_root}` in every engine test (`tests/tag_cache.rs` now does).
- **`TagRef`** (group *name* plus path, owned) lives in `tag_files/mod.rs` (P0), since E-A, E-B and E-D all use it.
- **`TagCache`** keeps the `definitions` path it is given (a `definitions()` accessor), so `with_provider` consumes its `PathBuf` (clippy `needless_pass_by_value`). If `_meta.json` can't be read, `with_provider` still builds the cache, and `get` then reports every group as unknown. Transient reads are `TagCache::read_tag` (raw, through the provider, uncached) and `TagCache::load_transient` (decoded, not kept). `TagCache` itself implements `TagProvider`. `decode_block` on a missing block returns no elements and a `missing` entry for the block.
- **`StructureBspModel.game` is `GameId`.** It has no `Default`, because `GameId` has none.
- **Math.** `blam_tags::math` has no `RealVector4d`, so `LightmapKind::Halo3Sh.compression` is `[[f32; 4]; 5]`.
- **Placement of types the design left unplaced.** These are in the owning package's file:
  - `ObjectType`, `GameModeFilter`: `objects/object_placement.rs`
  - `ScenarioSky`: `scenario_sky.rs`
  - `KdSupernode`: `physics/bsp3d.rs`
  - `Bsp2dRef`, `Bsp2dNode`: `physics/bsp2d.rs`
  - `CollisionLeaf`, `CollisionSurface`, `CollisionEdge`, `CollisionTestFlags`, `BspHit`, `CollisionError`: `physics/collision_bsp.rs`
  - `SeamMap`: `structure_seams.rs`
  - `RepairedPvs`: `scenario_pvs.rs`
  - `PortalActivity`, `MachineSphere`, `DoorPortals`: `visibility_portal_activation.rs`
  - `VisibilityVolume`, `SphereTest`: `visibility_projections_and_volumes.rs`
  - `PortalGraph`, `Portal`, `VisibilityRules`, `TraversalLimits`, `SeamMode`, `VisibleCluster`, `starting_cluster`, `instance_fade`, `portal_graph_build`: `visibility_collection.rs`
  - `Sh9Rgb`, `PrtStream`: `lightprobe_definitions.rs`
  - `LightmapRecord`, `PerVertexBlock`, `AirProbe`, `ObjectProbe`: `scenario_lightmap.rs`
  - `per_instance_uvs` reuses `blam_tags::render_model::PerInstanceLightmapUvs`.
- **Fields still to fill.** Structs marked "Fields: <pkg>" are empty or partial placeholders. The owning package adds fields freely; the names and signatures in §1.3 and §2.2–2.3 stay frozen.
- **Unspecified bodies.** Bodies are `todo!("<pkg>")` after `let _ = (args…);`. `structure_meta_merge_halo4` is `unimplemented!` (Phase 5).
- **`CreationOptions` and `VisibilityRules` are not `Copy`.** Both are passed by reference in frozen signatures, and clippy's `trivially_copy_pass_by_ref` rejects a small `Copy` type passed by reference.
- **clippy `module_inception`.** It is allowed on `scenario::scenario` and `structures::structures`, because they follow Ares's names.
- **Baboon.**
  - `next/mod.rs` and `core/shader_interface.rs` carry `#![allow(dead_code)]` until B-4 wires the host and B-3 uses the interface. Remove them then.
  - `run_frame` allows `clippy::too_many_arguments` (8 parameters).
  - `Gpu::WANTED` is fully defined (it uses `Features::union`).
  - Types the design left unplaced:
    - `Scene`: `scene/mod.rs`
    - `ResourceCaches`: `cache/mod.rs`
    - `View`: `camera/projection.rs`
    - `GpuError`, `UploadError`: `gpu/errors.rs`
  - Host exports, which B-4 may change inside its own files:
    - `install(ctx, Option<&egui_wgpu::RenderState>)`
    - `active(ctx) -> bool`
    - `draw_panel(ui, tag_key: &str)`
  - `src/core/mod.rs` gained `mod shader_interface;`.
- **The patch applies to every build.** The `[patch]` on blam-tags means every build compiles against `/Users/camden/Source/blam-tags-objsim/blam-tags`.
- **`windows` crate pin.** This cannot be done with `cargo update`. `cpal 0.15` (through `rodio`) requires `windows ^0.54`, so the resolver also gave `gpu-allocator 0.28` 0.54, while `wgpu-hal 30` uses 0.62. `cargo update -p windows@0.54.0 --precise 0.62.2` fails on cpal. Instead, the `gpu-allocator` entry in `Cargo.lock` was edited by hand to `"windows 0.62.2"` (within its accepted 0.53–0.62 range), so cpal keeps 0.54. `--locked` accepts the edit, and `cargo xwin check --release --locked --target x86_64-pc-windows-msvc --features wgpu-preview` passes, with `gpu-allocator` built against 0.62.2. A plain `cargo check` for that target stops earlier on macOS, because `ogg_next_sys` (blam-tags `audio`) needs the MSVC C headers, which cargo-xwin supplies. **Any `cargo update` or other re-lock can undo this. After one, check `grep -A11 'name = "gpu-allocator"' Cargo.lock` and edit it again.** Build with `--locked`.
- **Clean release build time with `wgpu-preview`:** 278 s (4 min 38 s) on this Mac after `cargo clean --release`, against 74 s for an incremental default build. Moderate: no need to keep `blam-tags-definitions` changes out of package branches yet.

### Critical Files for Implementation
- /Users/camden/Source/blam-tags-objsim/blam-sim/src/lib.rs
- /Users/camden/Source/blam-tags-objsim/blam-sim/src/tag_files/mod.rs
- /Users/camden/Source/blam-tags-objsim/blam-tags/src/render_model.rs
- /Users/camden/Source/Baboon-local/src/core/hlsl/emit.rs
- /Users/camden/Source/Baboon-local/Cargo.toml
