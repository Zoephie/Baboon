# MCC Sapien resource and allocation reference

**R5 is partial.** The default tag backend in the Reach and Halo 4 Sapien binaries inspected here is **`single_new`, the loose-tag reader**. H2A, Halo 3 and ODST have the same statically selected default, verified separately in each binary. The 3.5 GiB value found in all five is the fallback *virtual-address reservation* of a different resource allocator instantiated by the monolithic backend. It is not evidence of a 3.5 GiB working set, a level budget, or a default loose-Sapien allocation. TagTest and measured peaks remain open.

## Build identity and evidence

Read-only IDA/Hex-Rays inspection: initialized pointers, call sites, virtual method tables, and Windows API arguments. Addresses are preferred-image VAs. The MD5 column is IDA's stored **input executable** fingerprint; source directory labels are corroboration, not public kit version numbers. No process, level, or hardware measurements were made. A static call chain establishes behavior for the identified branch; it does not establish that a particular level, command line, or kit data set exercised it.

| MCC game | IDB under `~/Halo/` | Input MD5 | Preferred base |
|---|---|---|---|
| Reach | `haloreach_mcc/sapien.exe.i64` | `082b79c04d1cf3d1af6667df5193477a` | `0x140000000` |
| Halo 4 | `halo4_mcc/sapien.exe.i64` | `0478b0f4ab9ecfdb18e4e6aac58e0e3d` | `0x140000000` |
| H2A | `halo2amp_mcc/sapien.exe.i64` | `b9def95d239eb9afa3209cad29ea4026` | `0x140000000` |
| Halo 3 | `halo3_mcc/halo3_sapien.exe.i64` | `ce54a900e2a86fba1954f8b4b033f984` | `0x140000000` |
| ODST | `halo3odst_mcc/halo3odst_mcc_sapien.exe.i64` | `aaf8a55af9e4b229dafef10a32de4882` | `0x140000000` |
| Halo 2 Classic | `halo2_mcc/sapien.exe.i64` | `e6619fc849782e5fd46f6851fb1c0c5a` | `0x00400000` |
| Halo CE | `haloce_mcc/haloce_mcc_sapien.exe.i64` | `f4628accadfc1d6068d4b2992d71de35` | `0x00400000` |

## R1/R5: startup, selection and read

| Game | Default route verified in the executable |
|---|---|
| Reach | `WinMain` `0x140128b60` → Sapien launch `0x140124a70` → shell init `0x140076300` → tag-files open `0x1403dc940`. Default pointer `0x14217afe8` contains `0x14224a160`, the same table selected by explicit `single_new` in `0x1403dc3e0`. Its first entry `0x1406e3bb0` calls the single-tag factory `0x1409cbea0` with no external resource provider. |
| Halo 4 | `WinMain` `0x14016d170` → Sapien launch `0x140165870` → shell init `0x14007c0f0` → tag-files open `0x1404365e0`. Default pointer `0x1424c30c8` contains `0x1425cc480`, the `single_new` table in `0x1404362a0`. Its first entry `0x14073a230` calls `0x140a8d5d0` with no external resource provider. |
| H2A | Shell `0x14007ba90` → tag-files open `0x140434a20`; default pointer `0x1424c70a8` → `single_new` table `0x1425d07e0` (`0x1404346e0`). Init `0x140738890` → single-tag factory `0x140a8bf90`. |
| Halo 3 | Shell `0x140034980` → tag-files open `0x1403ab2b0`; default pointer `0x14132c298` → `single_new` table `0x1413fc800` (`0x1403aafb0`). Init `0x1405eac90` → single-tag factory `0x140753f30`. |
| ODST | Shell `0x1400383b0` → tag-files open `0x1403f73b0`; default pointer `0x141405338` → `single_new` table `0x1414d7920` (`0x1403f70b0`). Init `0x140672b60` → single-tag factory `0x1407dfd10`. |
| Halo 2 Classic | `0x563110` (`tag_files.cpp`) sets the configurable tags directory, with `"tags"` as the initialized buffer. This is a separate implementation; startup backend and resource routing were not traced. |
| Halo CE | The `tag_file_globals.single_file_open` diagnostics are referenced by `0x495fa0`, `0x496060`, `0x496460` and `0x496670`; `0x43bee0` has the tags directory diagnostic. These are discovery anchors only. The CE bridge disconnected before following them. |

Reach/H4's selectors recognize `default`, `single_new`, `monolithic_new`, `monolithic_new_xbox`, `simple_patched`, `shared_cache_builder` and `campaign_cache_builder`. The replacement routines `0x1403dcb90` / `0x1404367d0` call the previous shim's cleanup slot before installing another and invoking its initialization slot. On the default backend, its cleanup (`0x1406e3b50` / `0x14073a1c0`) clears the installed resource manager and destroys the backend; it expects the tag stream already closed. Halo 3 and ODST's inspected selectors have only the first three choices. Existence of these selectors does not establish a launcher switch or a fallback after a failed tag read.

**Loose tags.** Reach `0x1409cd230` and H4 `0x140a8e780` open a file stream and initialize a tag reader, clearing the partially constructed state on failure. H4's `0x140a8f370` and Reach's open routine themselves form `tags/<name>.<group-extension>` when given the tag name and group. The selected factories install the simple resource runtime managers (`0x1409a6170` / `0x140a797a0`). Their instance-reader methods `0x1409cd7e0` / `0x140a8ee70` acquire a resource context, invoke the common layout/persist read (`0x1409e0590` / `0x140a99f60`), then release that context on return if acquired. The stream-close methods separately take down the tag reader then the file stream (`0x1409cd920` → `0x1409cbcf0`; `0x140a8efe0` → `0x140a8d420`). Closing this stream is not proof that a loaded tag, resource handle, or upload has been freed.

**Explicit monolithic route.** Reach `0x1406e3620` and H4 `0x140739c00` build `tag_cache/blob_index.dat` and pass it to the monolithic factory (`0x1409d2050` / `0x140a92ed0`). Index and partition initialization is at `0x1409d0040` / `0x140a90e70`; the subsequent tag readers `0x1409d4650` / `0x140a948c0` look up tag and partition records, use an available prefetched range or a partition range stream, and report missing entries/partitions. H2A's separate `0x140738260` also passes `tag_cache/blob_index.dat`. No matched MCC `blob_index.dat` sample, session identifier, or actual selected backend from a process trace was used. The monolithic route does not follow from a successful default Sapien scenario load.

## R2/R5: allocation sizes and limits

These are requested byte sizes, bounds or bookkeeping capacities. Metadata, alignment overhead, shared mappings, and allocator high-water marks are not included.

| Sapien build | CPU game-state request / persisted subset (bytes) | Separate runtime state (bytes) | Separate early audio region (bytes) |
|---|---:|---:|---:|
| Reach | 27,721,728 / 13,303,808 (`0x140416600` → `0x14073f2c0`) | 4,915,200 (`0x14040e190` → `0x14072dc60`) | 196,608 (`0x14041a450`) |
| Halo 4 | 27,770,880 / 13,434,880 (`0x140459580` → `0x140824420`) | 4,886,528 (`0x140452320` → `0x1407f2040`) | 172,032 (`0x14045d4c0`) |
| H2A | 27,770,880 / 13,434,880 (`0x140457ab0` → `0x140823390`) | 4,886,528 (`0x140450780` → `0x1407f1c20`) | 172,032 (`0x14045b940`) |
| Halo 3 | 20,381,696 / 9,895,936 (`0x1403cb230` → `0x1405fb240`) | 4,718,592 (`0x1403c6860` → `0x1405fb070`) | — |
| ODST | 20,381,696 / 9,895,936 (`0x1404180d0` → `0x140686a40`) | 4,718,592 (`0x1404138c0` → `0x140686870`) | — |
| Halo 2 Classic | 4,186,112 (`0x5afea0` → `0x705500`, `MEM_RESERVE \| MEM_COMMIT`); `0x5b0390` rounds each suballocation to four bytes and checks cumulative size against 4,186,112 | — | — |

The first five PC game-state routines check `persist_size <= cpu_size` and allocate the CPU size once; the persisted subset is not a second pool. Reach and H4 report a zero guard-page size there. Their stage-labeled `"physical memory"` game-state and runtime-state calls go through the tracked pointer allocator to `GetProcessHeap`/`HeapAlloc` (`0x1401d44f0` → `0x1401decc0`; `0x14021a2b0` → `0x140227810`). The tracked allocator adds header/trailer/alignment space before calling the OS heap and contains a diagnostic for requests `>= 0xfff00000`. That diagnostic is not a process ceiling. The audio region is an observed `VirtualAlloc(MEM_COMMIT, PAGE_READWRITE)` request in the shell, smaller in scope than the sound engine's full state.

| Pool or structure | Verified static bound / allocation behavior |
|---|---|
| Tag-instance slots at default startup | Reach `0x1403d21a0`, H3 `0x14039a1d0`, ODST `0x1403e5e80`: 32,767 × 64 bytes (2,097,088 bytes of slot capacity) each. H4 `0x140425800` and H2A `0x140423c40`: 32,767 × 56 bytes (1,834,952 bytes) each for the live table and a separate table of the same size for stubs. These exclude referenced tag payloads, headers and the separate instance hash table. H4's load path `0x140417880` reports an exhausted live slot array through `0x14041c9e0`. |
| Contiguous resource-region emulation | Reach `0x140531500`, H4 `0x1405b2110`, H2A `0x1405b00a0`, H3 `0x1403ae0b0`, and ODST `0x1403fa1a0` call `VirtualAlloc(NULL, size, MEM_RESERVE, PAGE_NOACCESS)`: allocator callback size when nonzero, otherwise `0xe0000000` bytes (3,584 MiB). The allocator installed by each monolithic factory (respectively `0x1409d20a0`, `0x140a92f20`, `0x140a918e0`, `0x140757d70`, `0x1407e3b50`) has a size callback returning zero (respectively `0x1409d60e0`, `0x140075880`, `0x1400757e0`, `0x14002eb60`, `0x1400324d0`), so those configurations request the fallback-sized reservation. In Reach `0x140531660` / `0x1405317b0` and H4 `0x1405b2260`, growth uses `MEM_COMMIT` and shrink uses `MEM_RESET` (`0x80000`), not decommit. Backing-region teardown uses `VirtualFree(base, 0, MEM_RELEASE)` (`0x140531590` / `0x1405b21c0`). A smaller logical cache therefore does not establish dropped private commit. |
| Monolithic handle state | Reach `0x140ab60d0`, H3 `0x1407c5400`, ODST `0x14084c770`: 32,767 × 136 bytes = 4,456,312 bytes of datum capacity each. H4 `0x140ba4d60` and H2A `0x140ba41b0`: 21,844 × 176 bytes = 3,844,544 bytes each. Table/allocation headers and per-resource allocations are extra. These are not page counts or default loose-tag limits. |
| Resource paging | Reach `0x140a64b20` and H4 `0x140b25900` round required + optional bytes to the configured allocation alignment; if a resize is needed they pass the larger of current capacity or required bytes as minimum and the aligned sum as desired. A call flag controls acceptance of a short grant; the optional-completeness out flag checks actual capacity against the unaligned sum. The path diagnoses failure to obtain space. H2A `0x140b2a020` has the same check. This is a dynamic policy, with no one level-independent page-byte limit established here. |
| Halo 4 / H2A page metadata | `0x140b873f0` / `0x140b868c0` check tracked pages, segments and total pages against `< 0xffff` (the diagnostics have guards). H4 creates separate page, transient-page, async-request and mapping records. The `12` passed by H4 `0x140b873f0` into `0x140b22f00` belongs to segment-cache initialization; the index constraints alone do not yield a committed-byte budget. |
| Patched H4 backend scratch | `0x140a98d90` requests `0x20000` bytes (128 KiB), identified as `"patched tag file decompression buffer"`. This says nothing about decompression on the default loose path. |

The desktop pool census is incomplete: no measured required/optional totals for Reach m10 or H4 m020, no complete push/pop/observer ledger, no measured allocation failures or retention after close, and no CPU/GPU split, driver overhead, or adapter residency data. The early PC requests and the virtual reservation must not be added to an inferred 360 or MCC budget.

## R3/R5: active sets, retirement and reload

- **Reach zone transition.** The Sapien switch command `0x14014e120` checks for a different valid choice and enters `0x140100130` → `0x140434d90` → `0x140434da0` → `0x140432980`. The transition uses BSP masks (including an old/new intersection), runs old-side teardown and new-side setup, and calls the resource connect path `0x14042f480`. That path publishes masks, clears the old active resource-set pointer using `0x1405dadd0(0)`, builds a set using `0x1407611c0`, publishes it through `0x1405dadd0(new)`, then applies it. `0x140432980` has an explicit `"structure_bsp_resources_fixup was called"` diagnostic. The masks demonstrate logical selection and overlap handling; they do not identify every allocation retained across a switch.
- **H4 zone transition.** Sapien UI `0x1401781f0` → `0x140141b70` → `0x140468100` → `0x140468160` → `0x140466370`. The latter retains an old/new BSP mask intersection for transition work and calls the resource-connect routine `0x140463d70`. This routine publishes the selected zone and masks, performs conditional old-set cleanup, clears the active pointer via `0x14060b280(0)`, builds a resource set at `0x140826a00`, installs it through `0x14060b280(new)`, then applies it. This is separate from changing the tag-file backend.
- **Control versus pages.** Reach page setup `0x140a5db20` creates LRU bookkeeping, page state and async-request storage. On teardown, `0x140a726f0` → `0x140a5f0f0` checks that prefetch pages are locked, pending requests and page datums are empty, and no memory is stolen; it invokes resize with zero and disposes bookkeeping. H4 `0x140b3c220` also requests zero capacity through `0x140b8cfb0` → `0x140b25900` before releasing controller state. H4 `0x140b873f0` and H3/ODST `0x140779ca0` / `0x1408069e0` separately allocate page/request bookkeeping. These are paging-path anchors, not proof that the default simple manager uses monolithic eviction.
- **Monolithic handle release.** Reach `0x140ab6770` and H4 `0x140ba4fd0` branch on the handle flags to notify the backing resource service, notify an optional listener, free the per-datum allocation, then delete the datum. The manager teardown methods `0x140ab6620` / `0x140ba4e00` iterate any remaining handles and call those same disposal routines. This verifies ownership at the datum boundary; the first-draw consumer, page eviction/reload order under pressure, and GPU retirement are still open.

```text
Default Reach / H4 Sapien:
  launch → single_new → open tags/<name>.<group>
         → acquire resource context → layout/persist read → release context
         → close reader/file (loaded tag and render lifetimes can continue)
  switch zone → update masks → detach old active set → build/install new set
              → apply/fix up; exact surviving bytes and GPU lifetime unknown

Explicit monolithic branch in the same executables:
  select monolithic_new → read index/open partitions → resolve tag range
  resource datum/control + page demand → request minimum/desired backing
  level/cache disposal → drain page/request state; release datum/control
  backend teardown → release contiguous address reservation
```

## R4/R5: output versus memory policy

The resource manager limits do not define render fidelity. Use Sapien's selected scenario/BSPs, lighting, material and LOD outputs as the comparison; a lower working set is useful only if those outputs still agree. The practical knobs suggested by these reads are when to load, which backing allocation owns the bytes, what backing can be shared, and when it is safe to release. A smaller view over the same allocation, a permanently missing optional mip, or an earlier close of a still-referenced resource is not evidence of a faithful saving.

| Asset or behavior | Evidence in this pass | Still open |
|---|---|---|
| BSP, collision, visibility and lighting | Reach `0x14057e9b0` runs from BSP fixup, iterates active BSPs and rebuilds per-BSP records. `0x14057e160` chooses the tag-resource handle (`0x1405da1f0` dispatches to the current manager) or element 0 of an inline tag block, then sets up additional pointers including portal-list indices. Existing Sapien output traces in [`docs/scenario-preview-research`](../../docs/scenario-preview-research/) cover visibility, BSP/instance geometry and lightmap consumers. | Pair one BSP's authoring/control/payload ranges with reads, CPU copies, upload, eviction and reopen. Attribute collision, visibility and per-instance lighting independently. |
| Bitmap | H4 `0x14059c7a0` reads bitmap metadata directly or dispatches to `0x14059ca30` based on a tag flag. That branch selects a resource handle and only uses its payload if `0x14060abe0` finds it available through the active manager. H4 texture interop setup `0x1407e4160` has separate base, medium and high pixel-data ranges and explicit CPU copy operations; another branch expects the medium/high buffers empty. The Reach `0x140b1e920` and H4 `0x140bf32d0` high-resolution mip warnings refer explicitly to Xbox 360 anisotropy/blur. | The H4 setup code establishes split representation, not independent file paging or a runtime PC mip-selection policy. Trace actual PC mip selector call sites, file ranges, compression, GPU views and backing for each bitmap class. |
| Model and lightmap | Single-tag layout persistence is verified. The scenario-preview research has separate Sapien anchors for lightmap availability and UV/lighting consumers. | Match model geometry streams, lightmap mips and visual output to active sets. Establish independently addressable chunks and CPU/GPU lifetime per asset. |
| Shader and animation | No asset-specific storage or release path established in this pass. | Trace one loaded permutation and animation to their CPU/GPU consumers and exact ownership. |
| Sound | H4 shell sound init `0x14046e070` calls Wwise init `0x140849a60`, which tries `update:\init.bnk` then `game:\init.bnk`, and separately allocates 256 × 160 B sound instances and 128 × 20 B delayed instances. `0x140b179b0` walks bank events, initiates release and waits at the `"SoundBankReleaseAllImmediate"` synchronization point. | Match a specific bank/clip to requests, stream/voice release, retained buffers and playback timing. |

## Pending verification

No MCC TagTest executable was available in the open bridge set or found by a filename search under `~/Halo`. The `_tag_test.xex` string in Reach (`0x14191f5c8`) and H4 (`0x141bee668`) Sapien is not a TagTest build or trace. R5 needs a separate TagTest executable/data fingerprint and startup/selection trace before comparing it with Sapien. The matching kit revisions and exact executable command line for a measured session are also unknown.

For the paired reference runs, capture Reach m10 zone 0 → zone 5 → reverse and a matched Halo 4 scene. Log backend initialization and actual paths, page-state transitions and minimum/desired/granted bytes, CPU heap and private commit, adapter local/nonlocal bytes, and GPU retirement. Compare idle, first complete frame, settled, reversal, close and reopen. Tie the reads to BSP/mesh, texture and shader identities; record high-mip and LOD output at rest as well as during the turn. Until those traces exist, actual occupancy, peak, release on close, pressure behavior and 360/MCC/Baboon parity remain open.
