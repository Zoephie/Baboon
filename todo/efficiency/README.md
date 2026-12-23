# Baboon and blam-tags efficiency plan

**Goal:** Get the working set and runtime cost of previewing a level as close as practical to the Xbox 360 monolithic `tag_debug` build. Keep MCC rendering and simulation behavior, full editing fidelity, and responsive camera movement. Measure the additional cost of each editor capability separately.

**First milestone:** explain where the bytes go on Reach m10. Trace one BSP, one textured material and one shader from source to first draw, then through eviction and reopening. Prove that a preview can avoid reconstructing authoring data it never reads. Decide what to build next from the measured savings.

**Evidence and results:** [IDA inventory](ida/README.md) · [measurement commands](measurements.md) · [progress and open gates](progress.md) · [original Xbox](original-xbox.md) · [September 2004 Halo 2](ida/h2-xbox-2004.md) · [360 tag builds](reference.md) · [MCC Sapien](mcc-reference.md). Workload notes: [CE](ce.md), [Halo 2](halo2.md), [Halo 3/ODST](h3-odst.md), [Reach](reach.md), [Halo 4](halo4.md), [H2A](h2a.md), [support tools](tools.md).

This is a cross-repository backlog. `app/` below means the Baboon checkout, `engine/` means the sibling blam-tags checkout. Starting revisions: Baboon `0b62da84`, engine `a2776763`. Each checkbox needs evidence before closure. Record the revision, workload, before/after results, test or capture path, and any remaining exception next to its ID.

See the [per-game adoption table](adoption.md) and [compiled mesh integration requirements](compiled-mesh-integration.md) for the implementation decisions. The broad checkboxes below stay open where any acceptance condition still lacks evidence.

## 1. Define the comparison

The reference is an Xbox 360 development build consuming **monolithic tags**. Embedded layouts and editable tag structure can coexist with prepared resource data such as shader programs and vertex/index buffers. A symbol for a single-file, patched, monolithic or retail cache backend proves that code exists. Establish which backend the observed build selected and which calls executed before attributing behavior to it.

Use three comparable workloads plus an editor cost breakdown:

| Workload | Question | Evidence required |
|---|---|---|
| Reach and Halo 4 Xbox 360 `tag_debug`, monolithic | What was built offline, what was mandatory, and what could be reclaimed? | Build identity, matching data revision, launch path, allocator and paging traces. Label static bounds separately from observations. |
| Corresponding MCC TagTest and Sapien | What changed in content, resource policy, rendering and tools? | Separate process measurements, matched active zone, camera, quality, resolution and elapsed simulation time. |
| Baboon preview | What does the same visible scene cost to load, draw, move through and discard? | Engine-only harness and real editor runs using the same assets. Show both reference-size and native-size results. |
| Baboon editor additions | What do editable documents, history, inspectors, extra panes, search and background work add? | Start with an idle kit, add one capability at a time, then close it. Measure marginal and retained costs. |

The 1 GiB development kit is a constraint to investigate. Establish the usable pools, reservations and allocation rules for the actual executable. Do not equate installed RAM with the title's budget, an allocator reservation with committed memory, an on-disk tag with resident bytes, or a 360 render surface with a desktop allocation. The H2A prerelease `21659.14.04.17.1655.ca` includes `midnight_cache_debug` and compiled Sanctuary and Zanzibar maps. Treat those as cache-build evidence. Use Reach and Halo 4 for monolithic comparisons where content matches.

### Existing evidence

- [x] **B0** Prior Baboon `848f924c` release-test processes, Apple M5 Metal, 2460 × 1568, including load and camera turns: m10 Kiva zone 5 **3.44 GiB peak footprint / 2.81 GiB max RSS**; H2A Zanzibar **4.08 / 2.94 GiB**. Neither run held a frame or exceeded 33 ms during measured turns. Local logs: `todo/render-audit/plan/integration/memory-hbrhj2p8/`. These are distinct high-water metrics from one run each. No console or MCC process measurements yet.
- [x] **B1** `engine/blam-tags/src/monolithic/cache.rs` exposes partition resolution and tag bytes. `read_tag` hydrates resources from a whole cache block when present and can reconstruct authoring geometry. `render_geometry/resource.rs` describes Xenon and PC buffer tables. Verify which callers actually incur each cost.
- [x] **B2** Reuse `blam-tags-core/src/tag_files/{tag_skim,tag_payload,tag_heap_size,read_plan}.rs`: deferred reads, shared payloads with copy-on-write, heap estimates and layout-specific field lookups already exist. `blam-render/src/cache/` already shares buffers, loads textures asynchronously and evicts unused resources. Its budget permits visible resources to exceed the limit. `blam-audio/src/media/cache.rs` already budgets decoded clips.

## 2. Establish the reference and measurement tools in parallel

### R — Recover the original resource policy

- [ ] **R1** In the Reach `haloreach_tag_debug.xex` and Halo 4 `midnight_tag_debug.xex` databases, follow startup through backend selection, mount, tag open, resource request and release. Record conditions, addresses and sample `blob_index.dat` entries. Distinguish shipped defaults, overrides and fallback paths. Confirm executable/data compatibility; keep mismatched samples explicitly separate.
- [ ] **R2** Trace `physical_memory_initialize`, stage push/pop, temporary regions, resize observers and optional pools. Tabulate both kit memory configurations where supported: reserved, committed, fixed, reclaimable, scratch, debug-only, CPU/GPU shared, and separate eDRAM. Identify units, alignment, overlap, allocator failures and the budget left for resources. Mark unknowns.
- [ ] **R3** Follow `c_monolithic_tag_file_resource_runtime_manager`, control fixups, cache locations, active sets, pending/deferred/required states, page allocation, prediction, eviction and pressure handling. Locate actual callers of high-resolution mip selection and free/reload paths. Determine which data survives a zone change and why. Verify whether optional data is independently addressable for each asset class.
- [ ] **R4** For a BSP, model, bitmap, lightmap, shader permutation, animation and sound, make a table: embedded layout, control bytes, compiled payload, optional ranges, compression, runtime fixups, CPU copies, GPU storage, lifetime. Check both build tools and consumers. Include collision, visibility and per-instance lighting where present.
- [ ] **R5** Repeat the call-path checks in MCC Sapien and TagTest. Separate behavior that affects output from memory policy we can change. Record what remains platform-specific or unverified. If no running XDK is available, publish static limits and the missing measurements; leave actual peak and parity open.

**Deliverable:** `reference.md` with build IDs, evidence per row, per-pool budgets and a diagram of one resource's lifetime. The 360 build informs efficiency; MCC is the authority for visual behavior. Never infer MCC constants from matching symbol names.

### M — Account for bytes and time

- [ ] **M1** Add opt-in, low-overhead counters at source reads, parse, runtime conversion, upload, submission, retirement and eviction. Use stable resource IDs plus source revision and owner. Track backing allocation capacity once, separately from slice lengths, references and pins. Distinguish memory owned by documents, loads, worlds, panes, caches and in-flight jobs. Keep counters usable without recording per-allocation stacks.
- [ ] **M2** Extend `blam-render/src/cache/cache_budget.rs` (`HeldBytes`, `CacheStats`, `Owners`) and renderer reports. Include texture format and mip/layer counts, distinct buffer ranges, targets, pools, staging, alignment, pipeline/module counts, pending frees and readbacks. Label estimates. Reconcile with platform tools at the same instant; never add GPU estimates blindly to unified-memory footprint.
- [ ] **M3** Sample process footprint, RSS/private commit, mapped files, allocator live/reserved bytes and OS pressure. On Metal use Instruments/VM Tracker and Metal allocation traces; on Windows collect private bytes, working set and adapter local/nonlocal usage with PIX or equivalent. Record shared mappings and driver allocations separately. Report unexplained residuals and instrument overhead.
  - [x] [Compare macOS allocator and Metal counters after idle](progress.md#retirement-and-process-memory) on seven kits. Attribute remaining growth before changing allocator policy.
- [ ] **M4** Extend `app/src/app/tests/shots/scenario_rotation.rs` and engine load tests with timestamps: empty app → indexed kit → open document → parsed tags → built world → GPU warm → first complete picture → settled → turn → zone handoff → close → GPU drained → 60 s idle. Sample during phases to catch transient overlap. Preserve the stock test path as a control.
- [ ] **M5** Capture wall/CPU time, bytes read, seek/request count, decompression, allocations, queue depth and oldest job, upload bytes, first complete frame, p50/p95/p99/max frame time, GPU span, holds, missed resources, shader compilation and idle redraws. Tag time spent waiting for workers, I/O, device and presentation. Split cold application cache, warm reopen and OS cache state.
- [ ] **M6** Publish a reproducible runner, environment manifest, raw traces and summary. Pin both repositories, assets, backend, device, viewport, game settings, camera path, zone, seed and time. Store local paths and captures outside version control. Export aggregate numbers without kit data. Report repeated-run spread.

**Exit:** account for the top ten live allocations by category at peak and after settling. Show which owners overlap and what disappears on close. Investigate unexplained changes larger than measurement noise before claiming savings.

## 3. First implementation: bypass unnecessary reconstruction

Start after M1–M4 can measure the work. R1 and R4 gate interpretation of the console data. Improve the common MCC loose-tag path even if no matching 360 content is available.

- [ ] **P1 — Trace actual use.** Follow `app/src/core/source/{store,reads}.rs` → `blam-sim/src/tag_files/{tag_loader,load_documents}.rs` → `scenario/scenario_zone_state.rs` → mesh/texture upload. Separately follow monolithic browsing, conversion and preview where supported. Count full versus skim reads, whole cache blocks, author reconstruction, copies and unused payloads. Confirm that the source supports the operation before benchmarking it.
- [ ] **P2 — Separate read intents.** Keep the existing full reader for editing, export and conversion. Prototype metadata-only and selected payload reads via `TagSkim`/`TagDataAt` or an equivalent checked resource descriptor. Carry layout, source generation, partition/range, fixup tier and codec. Validate bounds, dependencies and stale handles. No hydration for a metadata listing. Preserve warnings and read-only status.
- [ ] **P3 — One compiled mesh.** Read only needed control and vertex/index streams. Convert endianness, packing, topology and vertex declarations once where required. Share immutable buffer ranges across instances. Compare against the existing reconstructed path for positions, UVs, normals, skinning, winding, draw ranges, picking and pixels. Keep fallback for unsupported formats and expose its cost.
- [ ] **P4 — One material.** Walk from layout and permutation to target shader and actual texture ranges. Preserve sampler state, curves, mips, alpha, swizzles and shader bindings. Identify which compilation stages are avoidable on a warm open. Xenon binaries require a compatible translation or rebuild for desktop GPUs.
- [ ] **P5 — Release and reload.** Evict the selected resources, redraw, edit a dependency, undo, reload and cancel during I/O. Reopen after a remount. Confirm byte-equivalent exports, fresh previews, no stale references and recovery after cache loss. Compare bytes read, peak and settled footprint, CPU and first draw against the full reader. Keep the prototype only if a real workload benefits.

## 4. Prepare reusable data for loose MCC tags

The proposed equivalent of the monolithic build is an **optional local cache of derived preview data**. Original tags, embedded layouts and unsaved documents remain authoritative. No source-kit changes or new required distribution format.

- [ ] **D1** [Inventory existing caches](cache-inventory.md) before adding storage. Map the effective keys and lifetimes of runtime forms, mesh buffers, decoded textures, shader translations, pipeline recipes and audio. Measure repeated work across two views, reload, zone changes and a fresh process. Choose the first expensive repeatable conversion demonstrated by P1–P5.
- [ ] **D2** Define a versioned, independently addressable record for that conversion. Include game/build, layout and resource identity, content and transitive dependencies, relevant options, converter version, platform format and GPU capabilities where needed. Use per-document generations for dirty inputs. Never publish unsaved data into the shared persistent cache.
- [ ] **D3** Implement bounded reads and writes, size and offset checks, atomic publication, concurrency control, cancellation, stale-entry cleanup, disk quota, inspection and clear/rebuild. Handle read-only/full disks, corrupt records and interrupted writes by returning to the source path. Track disk growth, write amplification and warm hit rate.
  - [x] Bound existing JSON recipe reads, stream writes to atomic staging, and exercise corrupt, oversized, failed and multisample cases.
- [ ] **D4** Extend only where measured: packed mesh streams and instance metadata; device-compatible compressed texture levels; collision/visibility acceleration data; material bindings and translated shader stages; animation seek tables. Separate portable data from driver-specific objects. Batch or prebuild on demand and allow background work to yield to the active editor.
- [ ] **D5** Prove invalidation for dependency edits, rename, changed schema or include, undo, kit switch, changed backend, driver update and same-size file replacements. Ensure cache hits still register source dependencies for the watcher. Compare cached/uncached output and first-use stutter.

## 5. Bound residency and work in flight

Size each area from the measured working set. For each one report the minimum needed to draw, optional quality data, reloadable copies, scratch peak and time to make evicted data usable again.

| ID | Area and starting points in `engine/` | Work and acceptance check |
|---|---|---|
| E1 | `blam-tags-core/src/tag_files/`, `blam-tags/src/{tag_file_backends,monolithic,iostore}` | Compare skim versus full parse; intern identical immutable layouts safely; detect small slices retaining large backing buffers. Batch adjacent reads where useful. Validate old names, endian variants, unknown fields, missing partitions and malformed ranges. |
| E2 | `blam-sim/src/tag_files/`, `scenario/scenario_zone_state.rs` | Count simultaneous raw, parsed and runtime forms, including the raw BSP held across geometry construction. Release final consumers early. Reuse unchanged BSPs and shared resources through zone changes. Preserve the edited-document snapshot for each load. Verify cancellation and handoff with old and new worlds alive. |
| E3 | `blam-render/src/main/{load_pool,preview_load,preview_refresh}.rs` | Deduplicate concurrent reads and conversions. Limit queued, decoding, ready and uploading bytes together. Reserve space for visible work, throttle speculative jobs and allow an oversized required job to progress safely. Cancel obsolete generations and release buffers on failure. Measure loader throughput and UI latency at several worker counts. |
| E4 | `blam-render/src/cache/`, `render/views/render_view.rs` | Classify required, pinned, requested, optional and reclaimable resources across all visible panes. Document eviction order, high/low watermarks and over-budget reasons. Charge transition overlap and defer destruction until safe. Force pressure, rapid reversal and device loss. No missing required assets, deadlock or refill loop. |
| E5 | `blam-tags/src/bitmap/`, `blam-sim/src/bitmaps/`, `texture_cache.rs` | Measure BC pass-through versus expansion, CPU shadows, upload padding, duplicate views and full chains. Preserve block compression where supported. Prototype coarse-first residency only for proven eligible textures. Verify actual backing storage shrinks; a smaller view alone saves no allocation. Protect masks, LUTs, arrays, cubes, volumes, lightmaps and exact-mip consumers. Compare slow approach, teleport and snapshot at full detail. |
| E6 | `blam-tags/src/render_geometry/`, `blam-sim/src/geometry/`, `geometry_cache.rs` | Count distinct streams, CPU shadows, per-instance UV copies, unused meshes and staging. Preserve compact vertex/index formats where faithful. Separate render, CPU picking, collision and export needs. Share source ranges or regenerate on eviction. Test LOD, imposters, decals, skinning and picking after reload. |
| E7 | `blam-shade/src/{translate,shader_compiler,hlsl}`, `blam-render/src/rasterizer/pipeline_list.rs`, `app/src/app/model_preview/common/shader_cache_policy.rs` | Separate preprocessing, translation, reflection, module creation and driver pipeline work. Audit executable-wide and include-wide invalidations. Reuse valid outputs across unrelated edits. Bound retained source, diagnostics, intermediates and permutations. Track misses on first turn, effect activation and device recreation. |
| E8 | `blam-render/src/{render,rasterizer,main/screenshot.rs}` | Plot pass-by-pass target lifetimes including HDR, G-buffer, shadows, depth copies, water, post, ping-pong, spare pictures and readbacks. Pool compatible non-overlapping targets; trim after resize, hiding and snapshot completion. Verify graph hazards, color/depth parity and per-view isolation at both resolutions. |
| E9 | `blam-sim/src/{structures,visibility,objects,physics,decorators,animations,effects}`, `blam-render/src/render/render_plan.rs` | Measure per-frame allocation, repeated visibility and sorting, retained instance tables, animation poses, particles, weather, lights and shadow casters. Reuse scratch by lifetime, update dirty ranges and avoid work for inactive zones. Validate timing, deterministic playback, offscreen effects and stationary camera turns. |
| E10 | `blam-audio/src/{media,mix,voice.rs,session.rs}`, `app/src/app/audio/` | Separate banks, compressed media, decoded clips, resampling buffers, waveform previews and active voices. Exercise long streams, seek, loops, simultaneous owners and missing media. Bound read-ahead and inactive retention. Require no new underruns, callback blocking or timing changes. |
| E11 | `blam-tags-model`, `blam-tags-definitions`, `blam-tags-{defgen,bindgen,derive}`, `blam-tags-py`, `blam-tag-shell` | Identify shared schema tables and generated code resident in the actual app. Measure tool-only build/import costs separately. Check bindings and shell callers retain correct lazy-read lifetimes. Avoid imposing editor initialization on one-shot tools. Skip changes where absent from measured workloads. |

For E1–E11, track completion separately:

- [ ] E1 tag I/O and layouts — [seven-kit load measurements](progress.md#tag-reads-zone-ownership-and-loader-pressure)
  - [x] Share the selected lightmap skim in H3, ODST and H2A, reuse layout buckets, serialize duplicate layout misses and remove the second PCA graph skim.
  - [ ] Attribute remaining bitmap read overlap to consumers, split upload gaps where justified and test changed generations under concurrent reads.
- [ ] E2 world and zone lifetimes
  - [x] Share Reach probe buffers and CPU sampling inputs, retire prefab merge inputs, avoid redundant suspension colliders and trim idle preview tables.
  - [ ] Measure canceled and hidden handoffs, active borrower overlap and slow reopen after the grace period.
- [ ] E3 loader concurrency
  - [x] Bound and coalesce pending stage and texture hints by owner. Measure 1/4/8 preview pool widths across seven kits.
  - [ ] Track nested worker pools and canceled generations through submission. Bound speculative bytes including sources and staging.
- [ ] E4 residency and pressure
  - [x] Distinguish warmed geometry from live draws, defer warm texture OOM recovery and nudge panes on a budget cut.
  - [x] [Overlap visible refills with preparation](progress.md#sanctuary-refills-under-pressure) and verify the 1 GiB Sanctuary crossing in five ordinary pairs, three residency pairs and an eight-route sweep.
  - [x] [Reduce simultaneous backing demand and repeated transfers](progress.md#texture-admission-and-simultaneous-backing) with graph-aware texture admission, shared typed scratch views and smaller heaps.
  - [ ] Investigate remaining instrumented stalls, rapid reversals, multi-pane pressure and device loss. Required Sanctuary backing can still exceed the soft limit.
- [ ] E5 textures
  - [x] Separate pre-use eviction from later reuploads, prioritize small feature images under pressure and compare total upload volume against control.
  - [x] [Keep verified RGB565 vertex probes packed](progress.md#packed-probes-and-cluster-grouping) and compare every possible word with expanded RGBA8 on Metal.
  - [ ] Measure staging and device-specific fallback costs. Validate additional packed formats and repeat GPU parity on other backends.
- [ ] E6 geometry
  - [x] Page authored instance lightmap UVs without splitting rows. Replay whole-mesh vertex page candidates and check camera turn traffic.
  - [x] Compare first-half visibility signatures with held-out camera samples. Group large imported BSP vertex pages by cluster ownership and check upload churn.
  - [ ] Verify picking and geometry reuse after edits, remounts and zone reversals with the grouped layout.
- [ ] E7 shaders and pipelines
  - [x] [Verify compatible translation packs and isolated pipeline recipes](cache-inventory.md#upgrading-the-executable) with two distinct releases on Metal.
  - [x] [Measure compiler phases, reuse job-local dependency validation and retire idle layouts and shader text](progress.md#shader-retirement-frame-staging-and-simulation) across seven games.
  - [ ] Check unrelated include edits, new effects, late workers and device recreation. Investigate repeated H4-family reflection.
- [ ] E8 frame resources
  - [x] Bound spare upload lists, stage indices directly, reuse tiled readbacks, and verify parked pictures and redraws on seven kits.
  - [ ] Measure overlapping resize, snapshot and hidden panes at both sizes on each backend.
- [ ] E9 simulation and frame CPU
  - [x] [Measure Reach imposter rebuilds](progress.md#imposter-runs-and-camera-turns), recycle retired vectors and compare triangle order during motion.
  - [x] Attribute six world phases and avoid retaining all object rows for particle draws. Check opening images against the previous renderer.
  - [ ] Profile CE visibility and effects, Kiva stages and Sanctuary effects. Compare moving animation and offscreen playback to matched MCC captures.
- [ ] E10 audio — [measurements and remaining limits](progress.md#audio-read-ahead-and-retirement)
  - [x] Bound queued recording lookahead, coalesce shared decodes and cancel withdrawn work.
  - [x] Verify seek, region wrap, simultaneous owners, close, reload and inactive PCM release on seven MCC kits.
  - [x] Exercise the render ring and endpoint reset with a device-free consumer; check real scene loops and missing media.
  - [x] Decode incrementally into shared PCM, withdraw superseded auditions and compare every output sample and process peak on seven long recordings.
  - [x] Bound long active PCM with asynchronous read-ahead. Check fractional interpolation, loop wrap after eviction, reverse seeks, shared ownership and teardown against seven kits.
  - [ ] Measure physical endpoint timing, cold storage under pressure and per-codec scratch allocations. Track read-ahead misses on real hardware.
- [ ] E11 supporting libraries and tools
  - [x] [Trace runtime schema ownership](progress.md#kit-refresh-and-schema-ownership) and keep generated build inputs separate.
  - [ ] Measure per-root alias scan, duplicate name tables, linked pages and standalone tool costs.

## 6. Reduce Baboon's incremental editor cost

Paths here are under `app/src/`. Run each test both alone and with a level open.

- [ ] **A1 — Open and refresh a kit.** Profile `core/source/{index,rows,tree,watch}.rs`, `core/game_cache.rs`, `app/{kits,browser,search,references}`. Count duplicate paths, strings, schema data, search results and reference graphs. Build expensive indexes on demand. Measure one edit and a real bulk refresh separately. Retain correct partial-scan behavior.
  - [x] Keep one owned path per watch burst and restore first-seen order outside the watcher lock.
  - [x] Borrow cached and touched entries and [verify group label reuse](progress.md#editor-catalogue-and-history) against the old tree on seven kits.
- [ ] **A2 — Browse and inspect.** Budget `app/browser/{thumbnails,thumbnail_library}.rs`, `app/ui_kit/`, material previews, images, fonts and icons. Virtualize large grids and blocks, cancel obsolete thumbnail work and release hidden textures. Check huge folders, fast scrolling, DPI changes and multiple windows.
  - [x] [Profile live allocations](progress.md#live-allocation-stacks-after-cold-reopens), share identical font files, map read-only macOS system fonts, and retire closed layout reports.
  - [x] Index saved dependency changes once for thumbnail invalidation and check latest-version ordering.
- [ ] **A3 — Documents and undo.** Measure `core/document/{journal,apply}.rs`, `core/recovery.rs`, `app/documents/undo.rs`, comparisons and scenario history. Count unique modified payloads versus shared snapshots. Avoid full copies on scalar edits. Test large block edits, undo/redo, recovery, save-as, external reload and unsaved dependencies. Never evict the only copy of user work.
  - [x] Skip known oversized history encodings until the remaining recovery budget can hold them.
  - [x] Share encoded inputs during undo and stash restore, verify failed linked restore, and reject invalid backed numeric edits before mutable traversal.
- [ ] **A4 — Preview owners.** Trace `app/model_preview/next/host/{state,view,level_load,clock,snapshot,device_lost}.rs`, object, HUD, animation and material previews. Exercise two views of one world, two worlds, hide/show, detach, close and recreate. Share immutable resources, isolate clocks and exposure, retire pending callbacks and stop idle redraws.
- [ ] **A5 — Editing scenarios.** Compare moving one object, adding a crate, changing a material and undoing each against fresh load. Rebuild only affected dependencies and upload changed ranges. Verify collision, selection, markers, lighting, shadows, references and live preview agree.
- [ ] **A6 — Bulk workflows.** Profile `app/{import,export,tag_ops,mods,chimp,compare,runtime_poke}` and `app/shell/worker.rs`. Stream large conversions, cap in-flight output and progress history, release canceled work. Compare exported geometry, tags and audio with the full-fidelity path. Test failure, retry and close during a job.
  - [x] Avoid the second encoded TIFF buffer. Compare output bytes and check failed-write cleanup.
- [ ] **A7 — Integration boundaries.** Attribute egui/wgpu UI, native windows, plugins and driver costs outside engine counters. Check background CPU, wakeups and memory after all previews close. Require a profile and an isolated reproduction before changing a dependency, allocator or build profile.

## 7. Regression matrix and completion rules

| Route | Stress and checks |
|---|---|
| Reach m10 | Zone 0 cold open → zone 5 Kiva → `m10_040` (389.49, 213.54, −12.51) → `m10_050` (469.59, 229.72, −34.73); turn in place, cross and reverse the boundary, return to zone 0. Inspect grass, distant rocks, mist, weather, lightmaps and streaming. |
| Halo 4 | Use matching 360/MCC assets where possible; m020 and Valhalla for lighting and heavy views. Exercise prefab merge, shadow changes, edit and undo. |
| H2A | Zanzibar sun/fog and Station 7; Sanctuary opening and approach. Inspect first particle use, blank sky, imposters and stalls. |
| CE, H2, H3, ODST | b30 underwater and exterior; Old Mombasa bridge and lamp; Guardian launch/reopen and effects; sc100 resize and VISR. Run the seven-game layer checks. |
| Editor stress | Shared and unrelated panes, object and HUD, simultaneous audio, full-size capture, rapid resize, repeated edits, canceled reload, kit switch, memory pressure, missing asset and device recreation. |

- [ ] **V1** Use release builds, fixed camera fixtures and identical settings. Run at least five paired trials for decisions; retain outliers and explain cache state. Compare matched 360 resolution when established, a documented 1280 × 720 control, and 2460 × 1568. Separate static visual checks from timed turns. Run Metal, D3D12 and Vulkan on native supported hardware.
- [ ] **V2** Repeat zone switches, open/close and canceled loads at least ten times. Separate bounded warm caches from allocations that grow each cycle. After GPU retirement and explicit trim, identify every surviving world, large payload and active job. No stale owners or sustained unexplained growth.
  - [x] Check render owner retirement after ten reopens on seven kits and ten additional Kiva zone round trips. Cancellation and unexplained memory growth remain open.
- [ ] **V3** Reproduce pressure using configurable test budgets. Record the lowest stable budget at full quality and the failure mode below it. A 1 GiB stress run is useful only with its scope labeled. Report separately any reduced-resolution or reduced-quality mode. Keep the normal mode faithful.
- [ ] **V4** Compare output to the uncached path and matched MCC captures. Check active zones, LOD thresholds, texture detail, geometry, audio timing and edit/save round trips. Never count a missing asset, dropped effect, lower mip at rest, delayed first complete frame or hidden stall as a win.
- [ ] **V5** Set per-category targets after R and M. For comparable assets report absolute bytes, bytes per visible instance/triangle/texel, peak-to-settled ratio, frame time, startup and reload cost. Explain the remaining difference by content, resolution, API, architecture, editor state or unknown. Publish regressions alongside gains. Do not claim console parity without a matched reference.

### Landing order

1. **Measurements and reference:** R and M independently. First review: one allocation timeline, one verified backend path, one list of the largest avoidable costs.
2. **Vertical slice:** P1–P5. Compare the existing reader and the narrower path side by side. Decide whether D1–D5 persistence, E2/E3 peak reduction or E5/E6 residency offers the biggest measured gain.
3. **Implementation batches:** prioritize by bytes saved, stalls removed and risk. Run independent editor work alongside engine changes. Keep each change reversible and record negative results to avoid repeating experiments.
4. **Release checks:** run V1–V5 and record remaining platform gaps. Commit engine milestones locally, pin the tested revision in Baboon, and verify a locked build without sibling overrides. Keep original tags, benchmark baselines and user data untouched.

For every change, record: `ID | revisions | workload | metric and units | before | after | spread | fidelity evidence | cost shifted elsewhere | decision`. A measured decision to leave an already efficient path alone is a valid outcome.
