# Efficiency work log

The [checklist](README.md) is the acceptance contract. A change in this log closes only the checks it demonstrates. Earlier per-game notes describe the sources at the time of inspection; use the revisions below when locating later changes.

## What is now established

### Live allocation stacks after cold reopens

Apple M5 Metal. `reach-stacks-fsp28vm8` used the `1031bda2` control with `MallocStackLogging=lite`, stopped by its parent at `before_reopen`. `idle-stacks-fms38iwk` used the new barrier and an experimental worker pool, subsequently removed. Counts below group live records containing each symbol, so they overlap. Compare within each process. The native report includes VM mappings; its byte totals are not malloc live bytes.

| Stack | Old idle 2 → 5, blocks | New idle 2 → 5, blocks | Change |
|---|---:|---:|---|
| `draw_tree_node_lazy` | 90,754 → 120,154 | 213 → 213 | `e3573b30`: opt in to row-position recording only in tests that consume it. This growth was test-only. |
| `document_layout_diff` | 108 → 192 | 50 → 50 | `a300cd6b`: replace the global per-document report table and egui job slots with kit view entries released on close and reload. Share the current schema with added-field previews. |
| `TagBlockData` | 49,108 → 58,294 | 49,100 → 58,274 | The first measured turn uses zone 5; reopens start in the opening zone. Some changes in the hot set remain. |

The `read_foundation_fonts` stack included 221,058,256 bytes, of which 197,018,528 were under CJK fallbacks. The two Chinese fallbacks selected the same 66,902,744-byte Songti file. Identical paths now share one `Arc`. Regular system font files on the read-only macOS root volume use file mappings; writable volumes and failures keep owned reads. No font families were removed. The new native stack still includes 154,145,840 bytes of fonts, including mappings.

`c979a42d` sweeps expired tag and runtime form entries on explicit trim, after releasing evicted strong references. `4e8493be` represents released owner IDs as exact 64-ID bitmaps, preserving holes and out-of-order releases. The latter still costs one map entry per occupied block.

`t6sabon5`, one matched release-test pair per game, 13 s natural idle, no stack logging. Live malloc and physical footprint in MiB. The old H2A run recorded one audio underrun; no new run did. These are separate overlapping measurements. The test recorder correction contributes to the measured heap reduction.

| Route | Live malloc old → new | Footprint old → new |
|---|---:|---:|
| CE | 316.8 → 106.6 | 389.1 → 183.1 |
| H2 | 380.1 → 170.3 | 595.3 → 285.1 |
| H3 | 359.5 → 147.6 | 561.8 → 349.9 |
| ODST | 385.3 → 177.8 | 611.9 → 416.5 |
| Reach Kiva | 417.2 → 189.8 | 1321.8 → 1246.9 |
| H4 | 375.8 → 161.5 | 615.6 → 413.1 |
| H2A | 371.2 → 154.4 | 569.5 → 387.7 |

`082vds8z`, ten Reach reopens after 13 s idle each, final worker policy. The first and last idle samples had 904,809 and 864,949 live blocks. From sample 3 to 11, malloc live was 194.15 → 195.61 MiB and net Rust bytes were 115.00 → 115.49 MiB. Reserved malloc stabilized at 1,772.22 MiB. Footprint varied from 636.86 to 1,269.94 MiB. No held pictures, audio underruns or tracked preview owners after idle. The old sustained increase in block count did not recur. Process footprint, residual live growth and cancellation still require separate investigation.

**Rejected experiment:** `s_dnp7oh`, six alternating same-binary pairs per route at 2460 × 1568. A persistent preparation pool reduced median process user CPU on Kiva (21.06 → 19.39 s) but increased p95 (21.75 → 22.14 ms), p99 (25.10 → 26.56 ms) and median paired peak footprint (+53.08 MiB, range −101.67 to +128.81). Both roles had one frame over 33 ms. H4 p95 was 12.62 → 12.70 ms and H3 12.01 → 12.07 ms. Removed the experiment and its dependency. The existing scheduler remains in production. `scratch-compare-e9hslc54`: all seven opening/eviction comparisons passed after removal.

### Imposter runs and camera turns

`c5183369` against `5759c087`, M5 Metal at 2460 × 1568. The same 60-step Kiva turn repeated 24 times (`4jl8cm15`). At step 21 the ordered imposter list was cached every time. At 22 it missed every time. These misses occurred on 1,104 of 1,440 frames. The layer now sizes the nonresident subset once, copies native wide indices in bulk and widens narrow indices from bounded slices. An evicted list gives up its vectors only when uniquely owned. Each replacement has a fresh Arc identity so the upload ring cannot mistake new triangles for an older list. The eight-entry limit, selection, stipple, order and visible quality are unchanged.

* Mean Kiva stage construction: 3.187 → 1.792 ms. Mean caller allocations in that phase: 462.53 → 448.96. The new median rebuild cost was 0.346 ms. Sanctuary had 268 rebuilds in 482 crossing frames; mean stage construction 1.359 → 0.605 ms. Neither Valhalla nor Zanzibar rebuilt an imposter run during those measured turns. This was one instrumented pair. Zanzibar audio underruns were 13 → 8; no such underruns on the other three routes.
* `686en_in` compared every rebuilt index with the previous ordered iterator on 276 Kiva and 268 Sanctuary rebuilds. All matched. Queue traffic remains about 3.37 MB of frame indices per Kiva frame. This change saves CPU work, leaving the transfer volume effectively unchanged.
* Six untraced pairs in each direction against the saved Baboon `23c6a2de` release-test baseline. `25532mc8` used the imposter and recipe changes; `rnpql9i1` reversed executable roles after the rain fix. Results below always read old → new. Each row covers 2,160 turns per role. Peak paired footprint deltas ranged from −124 to +106 MiB and −134 to +116 MiB respectively. No reliable process peak reduction.

| Kiva | Median ms | p95 ms | p99 ms | Frames >33 ms | Worst ms |
|---|---:|---:|---:|---:|---:|
| First six | 19.54 → 19.76 | 26.97 → 25.02 | 30.78 → 29.74 | 8 → 0 | 42.84 → 32.79 |
| Reversed six | 14.05 → 13.99 | 17.28 → 16.84 | 20.83 → 19.68 | 1 → 5 | 34.08 → 43.53 |

All five slow candidate frames in the reversed run occurred in a single burst at steps 9–13. UI time reached 29.45 ms and encoding reached 31.43 ms on different frames. The CPU optimization does not resolve all stalls. In the first set, Valhalla p95 went from 17.08 to 16.89 ms and Zanzibar from 12.97 to 13.86 ms. Each had one candidate frame over 33 ms versus zero on control.

**Rain regression:** The existing m30 ring test failed on the older `5fb10449` renderer and the first candidate. `16a5cc4d` shared flat backing for one-layer arrays; the rain hook checked the backing shape before requesting its array view. `30ad238a` uses the same view adaptation as ordinary materials. All 27 installed Reach and Sanctuary checks passed, including separate normal and HDR targets with weather enabled and neither pass when disabled. Seven opening and eviction comparisons passed (`scratch-compare-mhm8xo5e`). Single eight-route sweeps at 1280 × 720 (`o3hjosze`) and the 1024 MiB soft renderer budget at 2460 × 1568 (`dqd6fxnn`) had no held pictures or timed frames over 33 ms.

### Retirement and process memory

Ten reopens per game (`tn65gnp8`, `qwu41562`), including ten extra zone 0 → 5 round trips on Kiva. After the final 13 seconds of natural idle all tracked world and asset owners, views, queued mesh work, pending textures/pipelines, pipeline/module counts and logical GPU cache bytes were zero. No recorded audio underruns or held pictures. Kiva geometry at repeated handoffs stayed between 113.31 and 116.30 MiB. Reopening the document starts at the opening zone, not the measured Kiva turn.

`jxy13l3g` also waited 13 seconds **before** every reopen. Kiva's physical footprint rose from 1,073 to 1,401 MiB between the third and eleventh idle samples despite zero tracked preview owners. `eh9r62md` repeated Kiva with allocator detail. Over eleven idle samples live malloc grew from 404.16 to 419.79 MiB, reserved from 1,978.84 to 1,986.84 MiB and Metal from 16.94 to 26.39 MiB. The process footprint fluctuated between 781.85 and 1,426.30 MiB. Live allocation count increased from 969,276 to 1,086,429. Attribute these surviving allocations by stack before declaring the lifecycle bounded.

`8de513ee`, single close, 13 seconds natural idle (`toge22ja`), MiB rounded. The metrics overlap. One diagnostic `malloc_zone_pressure_relief` call after each reported sample returned zero bytes on all eight routes and did not change the immediate footprint. Left the production allocator policy alone.

| Route | Rust net | malloc live | malloc reserved | Metal | Process footprint |
|---|---:|---:|---:|---:|---:|
| CE | 262 | 318 | 502 | 12 | 393 |
| H2 | 311 | 379 | 739 | 12 | 594 |
| H3 | 282 | 360 | 628 | 12 | 559 |
| ODST | 306 | 388 | 1031 | 17 | 649 |
| Kiva | 332 | 413 | 1993 | 17 | 1459 |
| Valhalla | 300 | 374 | 795 | 12 | 600 |
| Zanzibar | 303 | 376 | 1280 | 12 | 568 |
| Sanctuary | 300 | 373 | 1116 | 12 | 769 |

**Editor:** `ce7922e2` moves watch burst paths once, tracks previously serialized large history sizes for budget retries, and streams the TIFF encoder's output to atomic staging. The encoder still has its own seek buffer. Byte comparison and partial-write cleanup passed. `92ef84c3` fixed a timing-dependent tutorial assertion that assumed a worker could never answer before the first receive; it still checks worker count and the eventual image or error.

### Frame tails and job dispatch

Apple M5, Metal, 2460 × 1568. All folder suffixes below refer to `baboon-efficiency-<suffix>` in local temporary storage. See [measurement options](measurements.md) and [cache inventory](cache-inventory.md).

* Guardian, five pairs against the older `1a2604ff` baseline, serial GPU completion and timestamps (`w5dyjemh`): median pre-wait 2.85 → 2.80 ms, wait 8.52 → 8.90 ms, total 11.42 → 11.76 ms. Independent medians need not add up. The wait includes driver and scheduling delays. One encoder (`loyqsg_f`) gave 9.42 → 9.55 ms; rejected.
* Direct vs buffered indices, same binary, five pairs (`fevxgfzy`): Guardian preparation 0.502 → 0.495 ms, but total 9.32 → 9.64 ms. Reach flush 0.692 → 0.186 ms while time inside stage preparation rose 4.72 → 5.26 ms. Halo 4's 40.63 ms frame spent 36.90 ms in encoding with only 9.03 ms caller CPU including tessellation. This does not isolate an index-copy stall.
* The pool starts scoped threads for each parallel batch. Caller-only preparation first improved medians on Reach and H4 (`e_t9qs34`, five pairs) and cut user CPU across the remaining routes (`kky0l0nd`). With engine `10084d5e`, subsequent runs (`zjcgg8ke`, `uavskwcl`, six same-binary pairs `neenyhgs`) did not establish a consistent benefit. H4 had three frames over 33 ms vs zero in the last comparison. Its slowest was 69.38 ms, 52.51 in UI. Keep forcing inline work test-only. `5759c087` skips temporary job vectors when a batch already runs inline. Live parallel thresholds remain unchanged.
* Engine `159bfab7` covers warm transparency passes beyond live H4 queue capacity, and prevents batching vertex ranges of unequal length. Seven opening/eviction comparisons against `5fb10449` passed (`scratch-compare-58mf0raq`). This check is distinct from matching moving MCC captures.

Final `5759c087` vs the `05cb1db0` release-test executable, five same-path alternating pairs (`7hw58y93`). Median of per-run values in ms, peak paired footprint difference in MiB. No held pictures.

| Route | Frame median | p95 | p99 | Frames >33 ms | Peak Δ (range) |
|---|---:|---:|---:|---:|---:|
| Guardian | 10.49 → 10.31 | 14.55 → 13.27 | 16.52 → 14.77 | 1 → 0 | +8.00 (−78.95 to +44.69) |
| Kiva | 18.36 → 18.58 | 24.55 → 25.98 | 28.15 → 30.28 | 4 → 13 | +5.33 (−99.53 to +65.22) |
| Valhalla | 9.94 → 9.73 | 15.44 → 14.83 | 18.48 → 16.82 | 0 → 0 | −7.31 (−44.83 to +14.23) |

Kiva reversed roles, six pairs (`wxbg_du0`, new executable labeled control): 17.74 → 17.97 ms median, 24.18 → 24.50 ms p95, 4 → 2 frames over 33 ms. In the initial five pairs the 55.78 ms maximum included 24.17 ms UI and 29.33 ms encoding with 0.001 ms waiting for the previous frame. Step 22 of cycle 3 exceeded 33 ms in both executables. The Reach frame-time gate stays open. Compare that angle and adjacent turns with per-phase simulation and scheduling traces. No process-wide memory reduction established.

Sustained follow-up `ztn8cx_w`: all 1,440 turns had matching thread and world samples and none exceeded 33 ms. Median 14.39 ms overall; 14.56 at step 14 and 14.18 at step 22. Stage construction went from 0.60 ms at step 21 to 1.79 ms at step 22; median visibility stayed near 0.92 ms. This recurring CPU cost does not explain the full prior stall.

### Editor catalogue and history

`b55b586c` indexes the latest saved thumbnail dependency per change batch and formats each distinct (group, name) once per tree build. Six alternating builds per installed kit compared every label and ordered index list. Median Groups build µs, followed by label counts:

| Game | Time | Labels |
|---|---:|---:|
| CE | 1063 → 505 | 12609 → 75 |
| H2 | 2357 → 1148 | 28195 → 96 |
| H3 | 4828 → 2374 | 57418 → 148 |
| ODST | 4841 → 2559 | 56388 → 161 |
| Reach | 5158 → 2539 | 62016 → 191 |
| H4 | 8466 → 4388 | 85085 → 216 |
| H2A | 2488 → 1195 | 23115 → 195 |

Run the ignored `measure_group_tree_rebuilds` test with `BLAM_TEST_*` pointing at installed `tags` folders. This excludes scanning and index hydration. `8bcb7ee8` and `989617af` share journal/recovery `Arc<Vec<u8>>` inputs with the parser, leaving owned vector and range inputs single-backed. Classic layout selection and rollback remain covered. Invalid backed numeric input can now fail before mutable block traversal. Successful scalar writes can still copy touched blocks, and linked edits still preflight the operations.

### Shader retirement, frame staging and simulation

Engine `4590c02b`, `24e21b28`, `264fd007` against `5fb10449` with Baboon `1a2604ff` plus matching world timers for the control. M5 Metal, 2460 × 1568, one traced pair per route (`baboon-efficiency-_ak06k41`). Spare staging counts unused CPU vector capacity. It excludes queue staging, active payloads and GPU buffers. The shader column measures retained library data 13 seconds after closing. Allocation counts are means on the calling thread in the object phase.

| Route | Peak spare MiB, before → after | Idle shader MiB | Object allocations/frame |
|---|---:|---:|---:|
| CE b30 | 3.10 → 1.66 | 0.69 → 0.69 | 350 → 362 |
| H2 Old Mombasa | 1.92 → 1.41 | 2.42 → 2.42 | 752 → 7 |
| H3 Guardian | 0.90 → 0.42 | 2.79 → 2.79 | 255 → 39 |
| ODST sc100 | 4.12 → 1.94 | 5.61 → 3.97 | 359 → 0 |
| Reach Kiva | 9.92 → 1.87 | 12.86 → 3.99 | 661 → 33 |
| H4 Valhalla | 5.82 → 2.00 | 3.97 → 3.97 | 664 → 37 |
| H2A Zanzibar | 1.94 → 1.00 | 6.58 → 3.97 | 651 → 9 |
| H2A Sanctuary | 15.25 → 2.00 | 7.84 → 3.93 | 0 → 0 |

Particle draws retain function snapshots for referenced owners. This avoids forcing the next simulation step to copy every object row. CE still spends about 1,104 allocations per frame in effects and 1,124 in visibility. Kiva stage construction averaged 1.46 ms against 1.39 ms; Sanctuary effects averaged 0.81 against 0.75 ms. These single traces do not establish a speedup in those phases. Draw counts varied during motion; the separate seven-kit opening and eviction comparisons passed (`scratch-compare-vxcga23y`), as did the parked-image grace and redraw tests. These comparisons use the older renderer as reference.

The index path writes ordered parts into queue staging and caps recycled CPU storage at 2 MiB and 16 lists per ring. A parked pane can surrender its spare destination after 60 app frames. Screenshots reuse unmapped readback storage across compatible tiles. Resolution, effect clocks, mip selection and residency policy for visible assets stay unchanged.

After settle, the eight candidate traces recorded zero further module creation or pipeline links during measured motion. Idle compiler tables emptied. A second run (`baboon-efficiency-5vs4woo5`) reopened each route after 13 seconds. There were no held frames or recorded audio underruns. Reopening recreated modules and pipelines, including 479 modules and 556 links on Kiva. Gen3+ emission stayed at zero. H4 and both H2A routes each repeated three preprocess and six reflection calls. CE/H2 translation is outside those timers. Driver work on reopen remains substantial.

The translator version changed and the first candidate trace did substantial compilation. Its Kiva process peak rose from 3,301 to 3,517 MB. Local reductions in the table cannot establish a process-wide saving.

Five alternating same-path release pairs without tracing, `baboon-efficiency-kamwjg87`, 2460 × 1568, `1a2604ff` → `0f585bc4` sources. All 80 processes passed with zero held pictures. Median per-run frame and p95 times in ms. Peak is the median of paired process footprint differences in MiB, with range.

| Route | Median | p95 | Peak Δ MiB (range) |
|---|---:|---:|---:|
| b30 | 4.08 → 4.05 | 5.11 → 5.11 | +0.73 (−1.53 to +6.86) |
| H2 | 3.78 → 3.75 | 4.89 → 4.89 | +10.70 (−10.62 to +67.59) |
| Guardian | 8.88 → 9.19 | 10.15 → 10.35 | +6.11 (−10.64 to +45.17) |
| sc100 | 11.56 → 11.25 | 16.14 → 12.82 | −7.89 (−28.36 to −1.39) |
| Kiva | 13.57 → 13.36 | 15.81 → 16.14 | +37.27 (−91.19 to +119.14) |
| Valhalla | 7.52 → 7.40 | 9.78 → 9.27 | −6.95 (−31.80 to −1.77) |
| Zanzibar | 6.79 → 6.35 | 9.79 → 9.38 | −23.09 (−353.42 to +283.95) |
| Sanctuary crossing | — | — | −11.81 (−321.42 to +284.62) |

Over 33 ms: control sc100 twice and Zanzibar once; candidate Kiva once (36.29 ms), Valhalla once (42.69 ms, including 22.35 ms prepare). Investigate Guardian and these tails before claiming frame parity. A 1024 MiB renderer stress pass (`baboon-efficiency-9uwszw2p`) completed all routes with one Zanzibar frame at 36.23 ms. This is a soft cache budget. The single 1280 × 720 pair after `05cb1db0` (`baboon-efficiency-3bjk5loe`) had no holds or timed frames over 33 ms; Zanzibar p95 rose from 4.70 to 5.63 ms. Sanctuary checks crossing stalls separately.

### Kit refresh and schema ownership

`05cb1db0` borrows catalogue entries for exact and folded refresh lookups and scans touched rows by position. The output remains owned. Saved search text and its lookup key share one allocation. Existing tests exercise partial reads, case variants, refresh worker counts, changed fingerprints and saved text across sources. A filesystem inventory estimates 2.94–25.88 MiB for two absolute spellings and one relative spelling per nonhidden file across the seven kits. This includes non-tags and excludes allocator overhead; it is a scale estimate only. Measure changed and unchanged refresh separately with a real isolated index.

E11 source audit at engine `264fd007`: embedded layouts, old names and typed decode plans are already shared. The build-time definitions plan is separate from runtime field bindings. `src/app/kits/kit.rs` keeps source names and merged editor names with different lookup precedence. Measure these and the first Reach alias scan (`blam-tags-core/src/tag_files/old_names.rs`) before changing lifetimes. Standalone shell and Python import costs remain separate. A3: byte-backed undo still enters a slice reader that copies into owned storage. Preserve retry and all-participant rollback before changing its ownership.

### Console mechanisms and the active editor

The [inventory](ida/README.md) covers 49 local `~/Halo` database files in 17 reports, including [September 2004 Halo 2](ida/h2-xbox-2004.md) and its identical copy. Duplicate IDBs of the same executable count once as evidence. No original IDB or source kit was edited. See [H2A console paging](h2a-xbox360.md), [tiers](h2a-mips.md), and the [MCC dispatch check](ida/h2a-mcc.md). The game-specific findings supersede proposals in earlier notes.

| Reference | Confirmed difference or opportunity | Decision |
|---|---|---|
| [Xbox CE and Halo 2](ida/xbox-runtime.md), [CE MCC](ida/ce-mcc.md), [Halo 2 MCC](ida/h2-mcc.md) | The classic tag build and cache build read different sources. A 64 MiB MCC read request can precede skipping payloads. The 2003 renderer repacks some resources. | Preserve the schema and edition-specific formats. Use owned inputs, selective classic bitmap reads, short-lived staging, and direct transfers for prepared data. |
| [Halo 3](ida/h3-console.md), [ODST](ida/odst-mcc.md) | The 344 MiB H3 arena includes other consumers. Required and optional pages have separate state. | Distinguish visible demand from speculative work. Preserve shader and mesh identities, and treat queued and retiring bytes separately. |
| [Reach console](ida/reach-console.md), [Reach MCC](ida/reach-mcc.md) | Both bind prepared index spans. Kiva's changing list misses whole-list reuse during turns. | Keep order and stipple. Compare material-class packing and group occupancy before adding GPU draws. [Index analysis](kiva-indices.md). |
| [Halo 4](ida/h4-console.md), [MCC](ida/h4-mcc.md) | Dynamic prediction in the tag build differs from the cache's precompiled prediction. Both use prepared geometry. | Reuse common BSPs. Reclaim only buffers whose CPU ID has no surviving owner. Keep shader and geometry conversion separate from page admission. |
| [H2A](ida/h2a-console.md) | The console draws resident ranges, while the loose MCC manager disables optional mip prediction. No optional tiers were found on the 325 readable referenced bitmaps in the sampled beam tables. | Keep the camera-only and bounded-neighbor experiments diagnostic. Neither passed the motion gate. [Policy and remaining work](camera-policy.md). |

### Five paired trials, first implementation milestones

`opencode/baboon-efficiency-huqma564` under the local temporary directory, M5 Metal, 2460 × 1568. Fresh release-test processes, 35 per role, alternating order. Control: `6e0936c5` with its locked engine. Candidate: `d8f3e48f…`, the instrumented binary from the second read study below, running with tracing **off**. The builds use the same engine source revisions as the changes leading to `ac71ef03` for the candidate and `a2776763` for the control, with different dependency locations (sibling source versus Git). Do not use elapsed process time as a cold-start comparison: recipe directories were separate but OS and shader caches were shared. These runs predate the later uniform, geometry retirement and idle-module changes.

| Route | Median paired change in peak footprint MiB (min to max) | Median frame ms, control → candidate | Median p95 ms, control → candidate |
|---|---:|---:|---:|
| CE b30 | −9.7 (−23.2 to +9.5) | 5.92 → 5.98 | 6.85 → 7.60 |
| Halo 2 | −162.6 (−182.8 to +37.2) | 5.33 → 5.32 | 7.41 → 7.10 |
| Guardian | −36.2 (−47.3 to −14.5) | 10.64 → 10.39 | 12.58 → 12.48 |
| ODST | −6.9 (−59.6 to +109.9) | 16.23 → 16.22 | 23.16 → 22.88 |
| Kiva | −118.0 (−143.8 to −61.6) | 20.27 → 19.04 | 27.23 → 25.39 |
| Halo 4 | +26.8 (−19.9 to +53.9) | 10.59 → 10.51 | 13.64 → 13.76 |
| Zanzibar | −316.7 (−578.1 to −34.0) | 8.46 → 8.43 | 12.63 → 12.00 |

16,200 frames per role, zero holds; 13 control and 8 candidate frames exceeded 33 ms. The largest candidate outlier was 49.064 ms. CE p95 and H4 peak warrant follow-up. [Animation attribution](animation.md) identifies a run-order dependency in Halo 4 uploads.

### Subsequent memory and rendering checks

Results folders in this section are under `$TMPDIR/opencode/`, prefixed `baboon-efficiency-` unless stated. The development builds have per-folder manifests. Single-run observations do not replace the paired trials.

- **Zone retention:** `5dy9eoac` versus `ow91wto7`, m10 zone 0 → 5 with ten further round trips, 360 turn frames and 60 seconds idle. Before `e0039066` cached geometry rose from 63 to 1,217 MiB. Afterward it remained at 119 MiB at every handoff following the initial load and dropped to 66 MiB after the turn. Peak process footprint: 5,576,692,488 → 4,117,140,016 bytes. Both had zero holds. Several other CPU changes landed in this interval. The direct evidence is the cache count and the synthetic test that keeps a shared range and in-flight GPU handle alive across ten replacements.
- **Guardian reopen:** `ywwsd02e`, ten reopens, all measured closes had zero GPU cache bytes and zero tracked live assets/levels. The app, shader modules and other caches remain resident. `s5yl9ij3` measured the effect of explicitly dropping completed modules after source trim: Kiva net Rust allocations fell from 897 to 319 MiB; Zanzibar from 601 to 351 MiB. `7hylq0p9` verified the 10-second automatic release without the module override: at 14 seconds idle Kiva went from 512 modules to zero and 892 → 312 MiB, Zanzibar from 259 to zero and 596 → 339 MiB. This control used 1280 × 720 and explicit raw/form trim. Reopening after the grace interval can require recompilation.
- **Uniform and index uploads:** `8vn5_c7x` versus `vw2b6qb_`, CE b30 stayed at 360 frames while upload-ring bytes fell from 747,655,056 to 382,228,368. The installed CE kit test confirms 17/13/9 register rows in the three environment vertex stages. Kiva's object uniform traffic fell from 1,119,061 to 49,647 B/frame after the frame-only tree timer moved to the view. The view indices remained ~3.36 MB/frame. Only 0.055% of Kiva imposter bytes were consecutive complete runs in `s5yl9ij3`. Do not attribute the uniform gain to index reuse.
- **Pressure failure:** the 1,024 MiB test (`1ml16lyr`) reached 127,145 texture inserts and 186,198 geometry creations before Zanzibar settled. Repeated speculative work brought its process footprint high-water reading to 83,724,766,832 bytes. The first warm-up correction (`k6103lvf`) reduced these to 987 inserts, 1,405 geometry creations and 4,430,646,776 bytes. Six holds still occurred on the first turn, and 115 on the Sanctuary approach. Pressure runs now have a configurable 4 GiB logical range-read safety cutoff. The 1 GiB renderer test is **not** a supported full-quality operating point.
- **Camera experiments:** `49cw3c_p` had eight holds on Zanzibar and four on Kiva; `buhbd0g7` with 512 MiB speculative source-byte allowance had six, three and 30 holds on Zanzibar, Kiva and Sanctuary respectively. Neither experiment is enabled by default. The default `s5yl9ij3` seven-route run had zero holds in 3,240 frames, one frame over 33 ms, and separately passed the Sanctuary crossing.
- **Correctness:** nine installed-kit scenario edit tests across seven games passed. Guardian's live doorway move and undo each changed one object and two instance rows. Their settled color/depth, placement state and bounds matched independent fresh loads. An expanded kit run also exposed a pre-existing duplicate sky sort on Cyberdyne: 14 blended entries appeared in both sorts. `0ec74faf` prevents the second submission and checks Sanctuary’s separate fog sheet remains. The focused Cyberdyne/Ravine/Sanctuary kit check passed. [Editor coverage](editor-coverage.md) lists the checks still needed.

**R1–R5:** [Reach/H4](reference.md) explicitly select the monolithic backend. [MCC Sapien](mcc-reference.md) selects loose files on the inspected Gen3 and later default paths. The [2003 Xbox Halo 2 tag executable](original-xbox.md) reads individual tags. No CE tag executable was available. These are static traces. A named arena is one piece of a build's allocation scheme. There is no measured XDK peak. The H2A prerelease map headers identify the two levels as `levels\sway\ca_sanctuary\ca_sanctuary` and `levels\sway\ca_zanzibar\ca_zanzibar`, build `21659.14.04.17.1655.ca`, `head`, version 12. These are different inputs from both the 360 monolithic builds and the loose MCC editing kit.

**M1–M6:** [Runner and counter definitions](measurements.md). First traced run `baboon-efficiency-kn_jsyx_` (binary SHA-256 `f161a1bc6d4d78654289113c6b5490da649da65df578126342e0d6f38b99e1c7`); follow-up `opencode/baboon-efficiency-8vn5_c7x` (`d8f3e48fe83297f83e967df73e69f6b4bf846ab77d2a32a95cdd66b37a5dd839`) under the local temporary directory. These development builds contain instrumentation; they span changes between milestones, so use the hashes for identity. Both used 2460 × 1568, M5 Metal, the same scenario fixtures and one process per route. Compilation overlapped parts of these runs. Use these reads and allocation counts for diagnosis only; timing must be measured independently.

### Logical reads through the end of the turn, MiB

| Route | Whole files, first → follow-up | Skim bytes | Range bytes | Follow-up GPU estimate |
|---|---:|---:|---:|---:|
| CE b30 | 87.95 → 41.12 | 0 → 1.93 | 26.73 → 26.68 | 147.86 |
| Halo 2 Old Mombasa | 543.34 → 341.08 | 0 → 3.25 | 140.90 → 140.56 | 219.65 |
| Reach m10 Kiva | 497.65 → 497.65 | 1,764.31 → 1,069.58 | 551.77 → 551.77 | 576.27 |
| H2A Zanzibar | 477.48 → 477.48 | 399.33 → 355.15 | 1,373.56 → 1,373.56 | 1,480.65 |

E1/E2: the classic bitmap reader now seeks over validated pixel/plate holes, and the later games start with a smaller read window after a seek. Reach and Halo 4 share a version-checked lightmap skim during one BSP assembly step. Skips do not change the requested mip levels. The classic installed-kit test passes on b30a and Old Mombasa's first lightmap bitmap, explicitly checking the skipped intervals, row counts and selected pixel bytes against the full reader. These changes reduce read traffic. The end-of-turn GPU estimates were unchanged across this pair. The high Kiva footprint remains a separate problem.

**M2/E4/E5:** On the follow-up run, the cache reported zero renderer bytes after close on all four routes. After a two-second idle the tracked level and asset strong counts were zero, including Kiva. Kiva's net requested Rust bytes were still 896 MiB after source trim. The remaining allocations require attribution outside the two tracked owners; closing the world alone does not free everything in the host.

**E3/E5 experiment:** `BLAM_WARM_BOUND_ONLY=1` disables two speculative material texture enumeration paths only in test-support builds. In `opencode/baboon-efficiency-s1imle_h`, Zanzibar's built-stage texture estimate dropped to ~1 MiB. After the warm draw pass it still reached 1,077 MiB (ordinary 1,078 MiB). Kiva reached 266 MiB (ordinary 268 MiB). Keep the editor's existing sweep: this experiment mostly delayed the work. Before changing quality or admission, identify the individual GPU backings needed by the real camera versus the all-cluster warm pass. No evidence here supports disabling an effect or dropping mip levels.

**E6/E8/E9:** `scratch-compare-4mv0vm8j` under `opencode/` compared dedicated and shared frame targets in 14 isolated runs. The seven opening-view comparisons passed the engine's existing pixel and draw checks on M5 Metal. These captures compare two allocation policies, not MCC output. CE b30 averaged 2,017,015 draw-uniform bytes/frame. Kiva averaged 3,367,138 frame-index bytes/frame and 1,119,061 object-uniform bytes/frame. Address those sources before considering a different allocator.

## Read overlap, speculative work and pressure

- `ed2d25f2` records file intervals by generation in opt-in kit runs. `BABOON_READ_INTERVALS=1` plus `--trace` adds `read_kinds` to each JSON report; the raw log includes per-generation totals. Exact duplicates are a subset of repeated bytes. Unversioned reads are reported separately. Tracking itself costs memory and CPU. These are application reads, including read-ahead; the OS can serve them from cache.
- In `baboon-efficiency-1upu5k65`, Old Mombasa `sbsp` reads were 186.86 MiB, 105.24 repeated, 81.62 exact. The four separate files match four classic BSP sizes. Kiva `Lbsp` reads across zones 0 and 5 were 1,032.34 MiB, 654.23 repeated, 592.22 exact. The renderer was extracting Reach water a second time after level assembly. Classic Halo 2 scenario validation and environment object sync each skimmed the same BSPs.
- The last 360 Kiva `imposter_span_eligibility` records in that run compare the same selection under two layouts. Class packing increased planned whole-run reuse from 668,520 to 708,264 bytes total. Eligible whole-group spans stayed at 20,446,728 bytes, which overlap the run counts. Keep the sort behind `BLAM_PROFILE_IMPOSTER_SPANS=1`; a gain of 110.4 bytes/frame does not justify it in normal loads. The instrumented path changes storage order and emits a census, so exclude it from timing controls.
- `0aaa2895` limits speculative mesh work across producers and the viewport to 128 descriptors and 64 MiB of conservatively charged backing and descriptors. It omits CPU draw metadata, skips duplicate offers per owner, and leaves required draws on the scene path. This cap excludes normal scene storage, separate stage/image requests and in-flight GPU work.
- `07f589e0` keeps visible priority through texture completion and publication, and evicts warm-only images before recently visible ones. **1 GiB pressure still fails**: `baboon-efficiency-_peht8xy` held 5 frames in the first Zanzibar turn and 117 across Sanctuary crossings. The previous pipeline-only trial had 7 and 114 respectively. These single runs show no reliable motion win. `BLAM_TRACE_WAITING_IMAGES=1` captures the pending image and stage; the runner now also reads the Sanctuary assertion total. Re-parsing `49cw3c_p` gives 30 stalls, despite the archived JSON saying zero. Keep the ordinary full-quality warm policy.

## Paired read check and release validation

`baboon-efficiency-dpf3o1ot`, Metal, 2460 × 1568, one instrumented pair per route. Control saved before the following two changes. The active routes each completed 360 timed frames per build with zero holds. These figures are logical bytes; neither a physical disk reduction nor a frame-time improvement follows from them.

| Change | Asset | Read MiB, before → after | Overlap MiB | Exact duplicates MiB |
|---|---|---:|---:|---:|
| `4e241ea5`: share cluster validation and environment-object skim | Old Mombasa `sbsp` | 186.86 → 105.24 | 105.24 → 23.62 | 81.62 → 0 |
| `344c604e`: assemble water with the selected lightmap skim and borrow batches in the renderer | Kiva `Lbsp` | 1,032.34 → 446.60 | 654.23 → 68.49 | 592.22 → 6.48 |

Baboon `91e6ddff` pins `344c604e`. `baboon-efficiency-z5_6pmzp`: 3,240 measured turn frames across all seven games, no holds or frames over 33 ms; the additional Sanctuary crossing also passed. `scratch-compare-oq2axxok`: all seven dedicated/shared comparisons passed. `eff-level-om0ac6js`: 34 passed and one ignored per run, same order, fresh temporary baseline and repeat. Earlier, running a subset without the preceding CE b30 case changed 529 pixels of the CE vehicle image; isolated repeats agreed. Test ordering still needs investigation. These are renderer consistency checks, not comparisons against Sapien.

## Bounded texture requests and unsubmitted frames

Engine `66245bab` and `44cf76b0`, compared with `344c604e` in Baboon `91e6ddff`. The default follows the existing device budget. Reserve estimated texture backing across queued, running and unpublished work, once per generation. Warm misses that cannot fit are deferred without installing a failure. A visible request can still promote a job or request it directly, and publication checks the actual size. Reclaim idle scratch ahead of texture history. These are logical cache limits: queued descriptors, CPU scratch, bind group references, driver memory and GPU retirement still need independent accounting.

The unsubmitted warm pass now resolves material images, filtering, pipelines and shared static geometry without writing disposable uniforms, view indices or dynamic streams. It no longer creates the corresponding draw bind groups. The live pass retains those operations. The loading gate stops scanning all pipeline entries after display. An experiment retiring single-use shader modules at first display (`u7cv1577`) reduced module counts but left active Rust memory similar. It was removed to avoid recompilation on later variants.

### Full-quality pressure checks

M5 Metal, 2460 × 1568. `BLAM_TRACE_WAITING_IMAGES=1` now records per-key use, publication, trim eviction and refusal. `texture_pressure.py` counts the first visible request after an eviction as a refill, not every frame waiting for it. Keys use the existing 64-bit hash in this diagnostic. Byte sums are by key; views may alias. The classifier covers trim eviction, not arbitrary tab closure.

| Budget MiB | Zanzibar holds | Sanctuary crossing stalls | Local trace suffix |
|---:|---:|---:|---|
| 1,024 before | 5 | 115 | `9pmcvi3t` |
| 1,024 after | 4 | 115 | `qszi4vy7` |
| 1,280 after | 3 | 0 | `en36nf6w` |
| 1,536 after | 0 | 0 | `5kxj786a` |

The 1,024 MiB goal still fails. After settling, Zanzibar’s first 60 frames requested 317 MiB of unique texture keys and had 19 refills and one cold request. Its test stops on the first failed cycle. Sanctuary’s 482 steps needed up to 863.6 MiB of texture keys in one frame and 904.9 MiB over the route, with 536 refills (852.2 MiB) versus four cold requests. All requested keys had known sizes. At settle, targets and geometry alone consumed 209 MiB there; the settle snapshot is not simultaneous with the busiest frame. Single trials cannot locate the minimum safe budget. Prefer reducing actual backing or anticipating camera motion over forcing the same limit on every device.

### Default regression check

`paired-admission-pr0r369n`: 32 fresh processes using the same temporary executable pathname, two alternating trials per build/route. Aggregate process CPU (user + system) 312.39 → 288.14 s. Cache state and order heavily affect startup; earlier separate-path captures (`u7cv1577`) were worse for the candidate. The same-path test alternated the first launch and reproduced a large penalty for whichever ran first. No cold-start or universal speedup claim.

| Route | Mean peak footprint MiB, old → new | Higher of two p95 frame times ms, old → new |
|---|---:|---:|
| CE b30 | 854 → 860 | 4.87 → 4.90 |
| H2 | 1,407 → 1,397 | 4.69 → 4.83 |
| Guardian | 1,663 → 1,647 | 10.44 → 10.55 |
| ODST | 2,069 → 2,038 | 13.56 → 12.80 |
| Reach Kiva | 3,296 → 3,247 | 16.21 → 18.08 |
| H4 | 1,656 → 1,670 | 11.54 → 12.60 |
| Zanzibar | 3,913 → 3,784 | 9.54 → 9.91 |
| Sanctuary crossings | 3,329 → 3,243 | 20.76 → 20.08 |

Both builds had zero holds across 6,480 timed turns and 964 crossing steps each. Worst candidate turn 27.687 ms; worst crossing 21.97 ms. Kiva and H4 tails need more samples. All seven old dedicated vs new shared opening renders passed (`scratch-compare-nybpkuwo`). Same-order level and first-shown tests against the old temporary baseline passed 34 per build with one ignored (`admission-level-haytcbbf`). These comparisons protect the previous output and do not certify Sapien parity.

## Simultaneous demand and texture reuse

Engine `b8f428da` adds frame-level accounting and removes a duplicate frame-buffer inventory walk. `53d92202` lets material groups keep the original image handle in place of its raw view. On eviction a bounded weak index allows an exact-key hit to recover the same live GPU allocation, without keeping it alive independently. `fe94e0ee` prioritizes opening and nearby portal-visible materials when predicted target demand exceeds the room available. A wider horizontal portal walk informs only speculative admission. It never changes camera visibility. Ordering affects never-drawn images, below visible history; the table expires after 120 displayed app frames. The default device budget, asset fidelity and whole-frame gate are unchanged.

### H2A at 2460 × 1568, M5 Metal

The previous [1 GiB study](#full-quality-pressure-checks) compared snapshots from different times. [Same-frame accounting](measurements.md#crossing-memory) now gives these results for `tuwitvt8` before and `o9yvw09b` after. Two candidate runs. Sizes in MiB.

| Sanctuary, 482 steps | Before | After |
|---|---:|---:|
| Frames with estimated demand above 1,024 MiB | 205 | 205 / 205 |
| Stalls | 114 | 93 / 91 |
| Uploads after eviction, after settle | 537 | 355 / 359 |
| Reuploaded bytes | 843.5 | 508.1 / 514.2 |
| Reused live backing, cumulative | 0 | 319.0 / 315.5 |
| Peak additional backing held by persistent bindings | 242.6 | 116.6 / 116.6 |
| Peak tracked live GPU storage | 1,265.4 | 1,170.0 / 1,172.4 |

At the first candidate's demand peak (app frame 5041, step 176), textures were 860.87, geometry 82.94, targets 149.05 and frame buffers 50.38: **1,143.24 MiB**. Visible reservations and finished worker backing were both 10 MiB and overlap the requested images. Finished worker backing peaked at 53.7 MiB over the crossing; queued/running and outstanding retirement were zero at the sample boundaries. No unknown demand frames. The second trial's demand peak was 1,145.92 MiB. The route cannot meet a hard 1 GiB target under this allocation scheme without further savings.

Zanzibar's first 60 steps previously had six holds and 23 refills. The candidate completed 720 steps twice with **zero holds and zero refills**; peak demand was 721.64 and 721.32 MiB. With detailed image and frame tracing off, `7v2i88fa` confirmed zero Zanzibar holds and 92/90 Sanctuary stalls. At 1,152 MiB (`j0zoahfk`) Sanctuary still stalled 62 times; at 1,280 MiB (`wcw6k92g`) both passed. These are explicit stress limits, not recommended defaults.

### Seven-game defaults vs Baboon 501cbd3d

`o062xqdu` and `8o97hzq1` used the same temporary launch path within each pair, reversed the control/candidate arguments for the second batch and verified hashes. Four trials per route per build, untraced. Each build completed 12,960 turn frames and 1,928 crossing steps with zero holds. Total CPU time was 383.69 → 378.30 seconds; worst turn was 21.88 → 23.60 ms. The traced pair alone (`vhfs06z1`) went the other way on CPU, 240.24 → 260.21 seconds. Launch order and cache state matter; there is no reliable universal CPU reduction here.

| Route | Mean peak process footprint MiB, old → new | Median of turn p95 ms, old → new |
|---|---:|---:|
| CE b30 | 855 → 854 | 4.84 → 4.83 |
| Halo 2 | 1,413 → 1,404 | 4.80 → 4.76 |
| Guardian | 1,658 → 1,658 | 10.54 → 10.54 |
| ODST | 2,037 → 2,040 | 13.10 → 12.95 |
| Reach Kiva | 3,270 → 3,251 | 15.47 → 15.28 |
| Halo 4 | 1,665 → 1,653 | 9.53 → 9.52 |
| Zanzibar | 3,919 → 3,898 | 9.34 → 9.34 |
| Sanctuary | 3,295 → 3,297 | crossing max 20.77 → 20.14 |

On the original `admission-level-haytcbbf` baseline the first full suite had a two-pixel H2A toggle mismatch (2/255 maximum, 1/255 tolerance). Both isolated repeats per build and a full candidate repeat passed without changing the baseline or tolerance. Root cause remains open. Guardian move/undo also passed separately.

## Geometry ranges and frame-buffer retention

Engine `68dd6105` adds the [range and buffer census](measurements.md#crossing-memory); `44ef85c2` changes uniform, staging, ring and imposter lifetimes; `10f2c127` limits individual lightmap UV pages to 256 KiB except for a single larger mesh. Camera visibility, authored index data, GPU frame count, resolution and texture quality are unchanged.

Sanctuary, 2460 × 1568, 1,024 MiB stress target. `osgiz_3u` before, two `j_0_7ome` trials after. All values below are MiB. Step 176 is on the first crossing and is the peak of simultaneous estimated demand in each trace.

| Quantity | Before | After |
|---|---:|---:|
| Mesh descriptor range union at step 176 | 48.99 | 48.93 |
| Protected geometry at step 176 | 82.94 | 75.55 |
| Frame buffers at step 176 | 50.38 | 29.94 |
| Index ring, three slots | 24.00 | 15.00 |
| Uniform backing beyond current ring/heaps at step 176 | 11.44 | 0 |
| Peak recycled CPU staging capacity | 35.42 | 16.86 / 17.00 |
| Peak simultaneous estimated demand | 1,143.24 | 1,115.66 / 1,118.10 |
| Peak tracked live GPU storage | 1,169.98 | 1,142.90 / 1,144.60 |
| Cumulative texture reuploads after eviction | 507.33 | 469.28 / 467.88 |

- The busiest index turn used 4.96 MiB. Large upload parts now grow in smaller aligned increments, each of the three parts still accommodates a whole turn. Frame-index writes reuse a dedicated CPU list. Group keys holding superseded uniforms are retired when backing sizes change. Prepared and submitted draws keep their own handles. Expired index and dynamic-stream memo entries no longer retain buffers indefinitely.
- The Halo 4 family assembles its instance-imposter indices per view. Warm and frame-indexed draws can request just the static vertex stream. The old scene index backing remains available on the CPU; real resident-index draws use the original full path. Reach retains its contiguous runs. `yoigwfie` isolated the buffer changes before the vertex-only path; `1cuxxfnm` then removed the 7.38 MiB Sanctuary GPU index backing.
- Reducing all page caps to 4 MiB, 1 MiB and 256 KiB (`nte_jc47`, `o7neesjd`, `gffodn87`) introduced 2, 4 and 3 Zanzibar holds and 46.1, 44.2 and 25.5 MiB of additional geometry uploads respectively. Rejected those settings. One Zanzibar mesh UV allocation was 20,374,576 bytes with just 3,824 requested. Smaller pages for fallback UVs alone reduced step 11 protected geometry from 218.79 to 199.59 MiB, with zero post-settle geometry uploads and zero holds across both 720-frame trials. Dense pages remain at 64 MiB. Packing preserves whole mesh runs, element alignment and original ordering.
- **Pressure still fails on Sanctuary.** Without frame-level tracing, `mx_y_b0q` had 92 and 91 stalls, similar to the previous 92/90. Demand exceeded 1 GiB on 202/482 detailed steps. At 1,152 MiB Sanctuary had 42 stalls (`h_seudvu`); at 1,280 MiB it passed (`03mni2gu`). Zanzibar passed all four runs. Lower backing use alone has not solved the full-quality crossing at 1 GiB.

### Defaults against Baboon `bcf96779`

`v2s4ci9t` and `n8h9bmwi`: same launch path, four trials per route, reversed roles verified by executable hashes, tracing off. Both builds completed 12,960 turn frames and 1,928 crossing steps with zero holds. Total process CPU was 367.24 → 358.87 seconds. Worst turn was 19.71 → 22.85 ms, worst crossing 20.79 → 20.42 ms. These differences are small relative to trial variability. Peak process footprint did not fall consistently, even where the GPU counters did.

| Route | Mean peak process MiB, old → new | Median turn p95 ms, old → new |
|---|---:|---:|
| CE b30 | 853 → 854 | 5.05 → 4.97 |
| Halo 2 | 1,409 → 1,414 | 4.96 → 4.94 |
| Guardian | 1,653 → 1,656 | 10.63 → 10.66 |
| ODST | 2,041 → 2,036 | 13.00 → 13.20 |
| Reach Kiva | 3,238 → 3,245 | 15.17 → 15.43 |
| Halo 4 | 1,663 → 1,664 | 9.45 → 9.86 |
| Zanzibar | 3,876 → 3,876 | 9.43 → 9.68 |
| Sanctuary | 3,289 → 3,289 | crossing max 20.79 → 20.42 |

`scratch-compare-txngxd82` passed the seven old dedicated vs new shared opening-view comparisons. `admission-level-haytcbbf/page-buffers.log` passed all 34 enabled level and first-shown checks against the unchanged temporary baseline. The ignored Guardian move/undo case passed separately. This is renderer regression evidence, not matched Sapien capture evidence.

## Texture transfer study

Engine `1eb8154e` exposes checked decoding into a caller's existing output range. `16a5cc4d` decodes eligible multipart surfaces directly into their upload chain, combines contiguous array or cube layers of a mip into one queue write, and shares native flat images with their single-layer array bindings. The weak index can recover a whole backing when only an alternate binding survives eviction. The upload path keeps the original resolution, format, mip count, channel semantics and layer order. Padded or permuted parts break a run. Compressed formats unsupported on a device retain the existing fallback.

### What is transferred

The Sanctuary 1,024 MiB diagnostic before these changes (`d315809t`) recorded 1,425.92 MiB of cache upload payload, including 471.07 MiB of repeated keys. The largest individual repeat was the bomb dispenser control map, six additional 5.33 MiB uploads. All duplicate-content candidates across distinct keys combined represented only 4.59 MiB by diagnostic hash. In the candidate (`m9xu7030`), cache uploads were 1,424.79 MiB including 467.03 MiB of repeated keys. Estimated demand still exceeded the target on 202 of 482 steps. Peak demand was 1,117.9 MiB. No shader-side reinterpretation of packed RGB565 or BC formats was enabled.

One instrumented default run per route, `nk40kxyu` and `04ie2yol`. The old uploader wrote each subresource separately. Comparing the same payload within the new run avoids conflating changes in requested keys with write batching.

| Route | Additional CPU copy avoided, MiB | Subresources → GPU write calls |
|---|---:|---:|
| CE b30 | 17.10 | 2,189 → 2,038 |
| Halo 2 | 40.88 | 4,180 → 4,045 |
| Guardian | 24.75 | 3,247 → 3,111 |
| ODST | 8.52 | 7,567 → 7,436 |
| Kiva | 1.40 | 12,233 → 10,909 |
| Halo 4 | 1.95 | 2,567 → 2,447 |
| Zanzibar | 16.72 | 7,704 → 7,427 |
| Sanctuary | 22.19 | 6,184 → 5,989 |
| Total | 133.51 | 45,871 → 43,402 |

The summed 3,325,316,752 logical upload bytes matched the cache payload in these runs. No repeated key uploads occurred at the default budget. The CPU savings and 2,469 avoided API calls are separate from the amount uploaded to the GPU.

### Gates against Baboon `bc50bbbc`

At 1,024 MiB, Sanctuary had 91/89 stalls versus 93/91 for control (`oocvxuax`). At 1,152 MiB both had 42 (`ri70cfv1`). At 1,280 MiB both passed (`emvi3gf6`). Zanzibar passed all pressure runs. A two-frame difference does not establish an improvement in stalls.

Four untraced default trials per route, same executable path and reversed roles checked by hash (`0lhku2si`, `jo32p23a`). Both builds completed 12,960 turns and 1,928 crossing steps without holds. Total process CPU was 389.28 → 387.04 seconds. Worst turn was 20.62 → 20.87 ms and worst crossing 21.04 → 21.13 ms. These small differences do not prove a speedup. The level and first-shown suite passed 34 checks against the unchanged `admission-level-haytcbbf` baseline; Guardian move/undo passed separately.

| Route | Mean peak process MiB, old → new | Median turn p95 ms, old → new |
|---|---:|---:|
| CE b30 | 854 → 853 | 4.98 → 4.94 |
| Halo 2 | 1,410 → 1,401 | 4.87 → 4.90 |
| Guardian | 1,663 → 1,647 | 10.69 → 10.59 |
| ODST | 2,031 → 2,023 | 13.00 → 12.83 |
| Kiva | 3,229 → 3,211 | 15.18 → 15.12 |
| Halo 4 | 1,661 → 1,645 | 9.09 → 9.17 |
| Zanzibar | 3,869 → 3,849 | 9.36 → 9.30 |
| Sanctuary | 3,284 → 3,259 | crossing max 21.04 → 21.13 |

## Audio read-ahead and retirement

Engine `724ad7da` and `5b09c03a`, [reproduction commands](measurements.md#audio-lifecycle). One live request anticipates up to three queued pieces in addition to the playing piece. Starting a piece exposes one more position. Replacement and cancellation withdraw interest without cancelling another queue, another session, a Wwise source or a world's explicit readiness request. The separate best-effort `MediaLibrary::prefetch` lane allows eight jobs; required requests can bypass this limit. Session replies are protected through delivery. Already running work can finish but an abandoned session response is discarded. A ready replacement does not inherit a previous wait's timeout.

The editor keys its audition state and decks by kit and tab. Simultaneous previews of the same decoded clip share one weakly indexed waveform summary. Closing a tab releases its ownership; moving or hiding it preserves playback. The last scene mixer is allowed to retire, followed by a ten-second grace period before inactive library cleanup. An audition-only close can also schedule cleanup. PCM held by a voice, waveform or sample borrower survives. Bank and package lookup sets can reopen on demand.

### Long recordings

`audio-lifecycle-xvqqisd3`: three trials per installed title, each with two simultaneous audition owners, a region seek and sample-checked wrap, and a scene request for that same recording. The scene deliberately uses the audition recording's identity; the separate scene tests exercise native routing and FMOD submission lengths. Every run decoded once for the three consumers, released all PCM after retirement, reopened and decoded once more, matched the sampled regions and released everything again. Final ready, pinned, pending, queued, running, cached PCM and open set counts were zero. The 21 recording trials and six queue/transport trials all passed.

| Kit | Length s | Encoded MiB | PCM MiB | One shared summary MiB | Median first / warm / reopen ms |
|---|---:|---:|---:|---:|---:|
| CE | 93.62 | 0.668 | 15.75 | 0.247 | 100.3 / 0.061 / 94.4 |
| H2 | 106.48 | 1.427 | 19.50 | 0.306 | 142.9 / 0.056 / 141.4 |
| H3 | 170.74 | 1.691 | 31.26 | 0.490 | 190.4 / 0.058 / 187.0 |
| ODST | 193.98 | 1.790 | 35.52 | 0.557 | 197.4 / 0.061 / 193.8 |
| Reach | 295.86 | 2.883 | 54.17 | 0.850 | 304.0 / 0.057 / 302.4 |
| H4 | 56.85 | 0.803 | 10.41 | 0.163 | 96.6 / 26.893 / 93.3 |
| H2A | 54.31 | 1.111 | 9.95 | 0.156 | 88.1 / 14.924 / 84.2 |

Cold here means first library request in a new process. OS caches are uncontrolled. Timings include the preview jobs, and warm Wwise playback still resolves its event even on a PCM hit.

### Queue, output and scenes

- The deterministic two-owner cancellation benchmark queues 96 distinct two-second pieces. Eager explicit requests decoded 96 clips (18,441,120 bytes); the new window decoded four (768,012 bytes) with identical output samples. Median time to render the tested prefix was 27.49 → 1.36 ms. This compares schedules in one binary, not entire scene performance.
- The real render worker fed a primed, device-free stereo consumer, with a two-block fill target and four-block capacity at the widest layout. Steady, after seek submission and after reset each consumed 524,288 frames without underruns in all three runs. Reset intentionally discarded 4,096 samples and returned a silent 1,024-frame block. This primed benchmark does not test physical deadlines.
- `audio-scenes-pko9t2rl`: all 21 opt-in engine cases passed. Reach Forge had zero dropout windows in 35,994 checks. The H2A Relic test previously reported zero Wwise starts despite audible output on both the old and new engines. Counting unique starts throughout the run instead of only the final rotating history found 284 voices; peak 0.1950 and RMS 0.02189 were unchanged. Some silence-named Wwise posts still report `UnsupportedCodec`, separate from media decode failures.
- `baboon-efficiency-mavgy9yd`: the virtual paced reader recorded no underruns through drain. All 3,240 turn frames and 482 Sanctuary steps completed without held pictures at the default budget. Peak decoded cache MiB: CE 4.11, H2 5.23, Guardian 9.45, ODST 12.40, Kiva 21.39, H4 14.66, Zanzibar 75.59, Sanctuary 83.80. Every 13-second idle sample had zero cached PCM, pins, pending jobs and open FMOD/Wwise sets.

### Incremental decoding and shared PCM

Engine `ceaf0ef3` and `7af69d26`. Opus, FMOD and Wwise Vorbis emit packets; inline PCM, Xbox ADPCM and Wwise PCM emit blocks. CE crosslaps in float and emits at most 4,096 frames at a time, retaining one stream's planes and the previous tail. An unsuccessful decoder can discard provisional samples before a retry. The worker validates lengths, applies playback boundaries and shares its allocation with the cache, scene and waveform. Capacity counts toward the budget. The stereo fold for wider auditions is still separate.

Withdrawing the last waiting session or audition now signals the running decoder. Other owners keep their delivery. A worker that saw cancellation and then gained another owner restarts before publishing. Bank invalidation and shutdown also stop obsolete decoding. The callback still reads validated, directly indexed PCM.

`audio-lifecycle-g7o62tlo`: three pairs per title against Baboon `01fdee65` with engine `5b09c03a`, using the [reference probe](measurements.md#audio-lifecycle). All 277,700,244 interleaved sample comparisons and all EOF checks matched. All 48 cases passed, including the queue and primed transport checks. Each title ended with zero cached and pinned PCM. Medians below are macOS process peaks over the complete lifecycle, and first preview latency before reference I/O. The reference ran first in each pair. Small timing differences with three pairs and uncontrolled OS caches need more trials.

| Kit | Peak footprint MiB, old → new | Peak RSS MiB, old → new | Cold ms, old → new |
|---|---:|---:|---:|
| CE | 98.98 → 28.69 | 113.38 → 43.33 | 97.19 → 95.36 |
| H2 | 72.75 → 31.47 | 87.05 → 46.05 | 143.81 → 142.37 |
| H3 | 128.34 → 67.88 | 143.52 → 83.28 | 191.09 → 198.71 |
| ODST | 125.80 → 56.36 | 141.03 → 71.78 | 211.88 → 206.81 |
| Reach | 186.06 → 75.11 | 201.38 → 90.66 | 316.73 → 306.53 |
| H4 | 89.98 → 68.58 | 104.11 → 82.92 | 95.00 → 97.10 |
| H2A | 67.55 → 45.02 | 81.67 → 59.33 | 86.22 → 88.77 |

`pcm-scenes-a_0ezb2c`: 21 engine checks passed, including all seven scene routes and 35,994 Reach Forge windows with zero dropouts. The primed transport had zero underruns in steady, post-seek and post-reset runs; the deliberate reset itself returned its expected silent block.

Metal + paced virtual audio, default budget, 13 s idle. The initial sweep (`baboon-efficiency-1z3y06ly`) overlapped a release build and recorded one 256-frame underrun at Zanzibar's first turn. The first sample showing it had no pending decodes. Three isolated Zanzibar repeats (`baboon-efficiency-lald9xa7`) were clean. A separate eight-route paired sweep with no build running (`baboon-efficiency-vazaakol`, `c03d1569` vs `01fdee65` with the probe) showed zero holds and zero recorded underruns in both builds, no turn frames over 33 ms, and zero idle PCM, pins, queued/pending jobs and open sets across all 16 processes. Sanctuary reports traversal steps separately. Cause of the first miss remains unconfirmed.

### Bounded PCM for active recordings

Engine `375bad54`. Clips through 4 MiB use their resident buffer. Larger decodes write to a private temporary file, prime two pages before publication and share eight 128 KiB PCM pages. A bounded queue holds weak references for a single asynchronous reader. Dropping the last owner cancels pending reads; an in-flight page can finish. Each device cursor can keep up to four additional pages alive after eviction (current, previous, loop start and successor). Scene workers hold windows during mixing. The clip cache budgets resident reservations and temporary bytes separately against its configured target. Active owners and pending deliveries can exceed these soft targets. Wider auditions have a separate bounded stereo fold. Waveform generation and WAV export read blocks without replacing playback pages.

`audio-lifecycle-c3grm3p8`, three paired processes per title vs `d5d3e2f5` / engine `7af69d26`. 48/48 cases passed. All 277,700,244 interleaved samples and EOFs matched. Each long clip reserved 1 MiB for its shared pages. Its temporary file equals the old PCM size. No paced or unpaced misses occurred in the continuous probes. Maximum wait after a seek command was 73 µs. These data were recently written and likely in OS cache. All trials retired with zero cached PCM, pins, pending work and open sets.

| Kit | Temporary MiB | Median process peak MiB, old → new | Median first preview ms, old → new |
|---|---:|---:|---:|
| CE | 15.75 | 28.14 → 16.25 | 94.26 → 96.40 |
| H2 | 19.50 | 31.33 → 15.70 | 140.84 → 145.53 |
| H3 | 31.26 | 68.48 → 45.25 | 193.74 → 191.69 |
| ODST | 35.52 | 56.98 → 27.19 | 198.53 → 202.17 |
| Reach | 54.17 | 75.83 → 25.84 | 301.25 → 308.99 |
| H4 | 10.41 | 68.67 → 69.94 | 94.40 → 96.55 |
| H2A | 9.95 | 45.42 → 43.42 | 87.09 → 89.41 |

`paged-scenes-9_j6bbnr`: 21 engine checks passed including 35,994 Reach windows with zero dropouts. `baboon-efficiency-xtrvq7ov`: eight paired Metal routes recorded zero holds, zero virtual underruns and zero idle audio ownership after 13 seconds in both builds. Peak scene cache MiB: CE 4.11 → 4.11, H2 3.69 → 4.11, H3 11.49 → 8.45, ODST 12.64 → 11.66, Kiva 16.45 → 15.04, H4 14.83 → 10.66, Zanzibar 75.11 → 69.52 and Sanctuary 82.68 → 65.02. Scene content and scheduling can vary between runs.

**Limits:** Playback still begins after validation. Disk space and file cache use increase. Device reads never wait on the file, but an unavailable page defers the next sample and can cause audible silence. Cold scene worker misses and exact waveform zoom reads can block. CE can retain one stream's float planes, plain Ogg fallback can collect a whole stream and foreign inputs can arrive as a full vector. Wwise packet reconstruction and bank opens can finish before cancellation. Physical-device timing, pressure testing and per-codec scratch remain open.

## Tag reads, zone ownership and loader pressure

Engine `12574cc2`, `1a95496f`, `be678d6d`. Compared against Baboon `35130c6d` / engine `375bad54` on M5 Metal at 2460 × 1568. `baboon-efficiency-hhc68dn_` and `baboon-efficiency-6k9moatw` each loaded seven loose kits, turned the camera, closed, reopened and closed again. Reach also did one extra 5 → 0 → 5 round trip. Scene mesh, instance and material counts matched at each observation. Whole + skim + range reads below stop at **first close**. The source-cache column is **candidate only**, comparing the last close with 13 seconds of natural idle. The older harness forced an immediate trim after the final close.

| Route | Logical reads MiB, old → new | Raw + runtime cache MiB, closed → idle | Document → built ms, pool width 1 / 4 / 8 |
|---|---:|---:|---:|
| CE b30 | 69.73 → 69.76 | 27.45 → 27.45 | 200 / 105 / 104 |
| H2 Old Mombasa | 403.37 → 403.65 | 135.07 → 45.34 | 623 / 507 / 493 |
| H3 Guardian | 507.36 → 496.50 | 74.00 → 13.26 | 490 / 223 / 194 |
| ODST sc100 | 821.26 → 801.58 | 274.05 → 21.05 | 931 / 366 / 352 |
| Reach m10 | 2,219.87 → 2,219.87 | 428.26 → 44.71 | 2,203 / 832 / 785 |
| H4 Valhalla | 447.47 → 446.01 | 171.74 → 41.18 | 476 / 317 / 333 |
| H2A Zanzibar | 2,203.86 → 2,051.42 | 222.43 → 47.40 | 1,167 / 973 / 976 |

- **E1.** The lightmap change reuses a version-checked first candidate within one BSP assembly. Alternative H3/ODST selections retain their existing order and validation. Across both opens, exact duplicate `Lbsp` MiB fell from 48.03 to 26.31 on Guardian, 108.12 to 68.77 on sc100 and 731.33 to 428.07 on Zanzibar. Classic range bytes varied slightly. The candidate recorded 10,087 shared layout hits including eight after waiting for another parser. One-state form queries avoided 282,067 temporary answer lists. Single-piece inline audio can take ownership of an independently read byte range. No cross-load byte cache was added.
- **E2.** Kiva avoided 107.59 MiB of cumulative packed lighting/table construction. This counts reuse across jobs and consumers, not simultaneous savings. The Reach Forge kit test verified shared pointers during a handoff. CPU texels share exact resolved images/mips while held. Prefab reports retain authored imposter inputs and dependency versions, while source structures survive only through parallel assembly. Suspension borrows active structure collision; effects build colliders from the final pose. When all preview claims have gone for ten seconds, a worker trims the global raw and form tables to 1/8 and 1/16 of the active budget, capped at 32 and 16 MiB. Closing one kit detaches just its raw entries. Active borrowers retain their handles. All seven idle samples had zero tracked levels, assets and renderer bytes. These cache charges exclude other owners and native allocations.
- **E3.** Across the lifecycle captures the 16,384-entry stage/texture queue accepted 206,388 hints, coalesced 684,344 and declined 2,745 on contention. None hit capacity. Draws still request required resources independently. The last column uses separate single trials `7glrz_zm`, `_dg1y_2t`, `874c200_` without interval tracking, in that order. This is the first build milestone, before the first complete picture and before Kiva switches zones. No default thread change based on these samples. Zanzibar had 0/3/1 virtual audio underruns at widths 1/4/8. In three alternating pairs (`picgwu2l`) the candidate recorded zero and the control recorded three in one run. The source of the intermittent misses remains open.
- **E4.** Warm-only geometry goes before live history. A real draw promotes existing backing; pressure-evicted buffers wait for a draw. Speculative texture failures no longer spend the visible retry. A lower device budget can nudge stationary panes without waiting for another 64 MiB growth. At 1 GiB (`r79ytgdv`) both Zanzibar turns passed, but Sanctuary **failed** with 89 control and 90 candidate stalled steps. The pressure gate remains open.
- **Validation.** `scratch-compare-bevihonv` passed all seven saved-renderer versus candidate opening comparisons. The uninstrumented `gex59d4l` pair had zero held pictures over all eight routes, zero turn frames over 33 ms and similar p95s. Process peaks varied: Kiva 3,192.5 → 3,236.2 MiB and Sanctuary 3,168.2 → 3,187.0 MiB increased, while the other six fell. Single pairs do not establish an overall process-memory or timing improvement. These compare editor revisions, not Sapien captures.

## Sanctuary refills under pressure

Engine `9d01ab86`, control Baboon `466d0761` / engine `be678d6d`. M5 Metal, 2460 × 1568, full-resolution 1,024 MiB **soft cache target**. [Reproduction and metric definitions](measurements.md#crossing-memory).

The control drained texture workers before preparing the frame. A draw missing an image then had to wait until a later frame, even when the worker completed quickly. After eviction, actual material bindings now request missing images as soon as overrides are resolved. Workers run while the renderer prepares ready draws and writes their buffers. One nonblocking check takes completed visible work within the remaining publication allowance. Delayed draws bind once, and the original submission order is restored. Pressure-only pipeline warming also follows the actual frame target sampler types. The whole-picture gate, resolution, mip levels and memory target are unchanged.

| Sanctuary, 482 steps per trial | Control holds | Candidate holds |
|---|---:|---:|
| Alternating pairs, ordinary (`vruo1y11`) | 93, 90, 91, 90, 92 | 0, 0, 0, 0, 0 |
| Residency counters (`b7_o3rny`) | 92, 91, 91 | 0, 0, 0 |
| Detailed frame and image tracing (`5msex3ft`, `eaf92011`) | 91 | 3 |

The detailed control measured 23 holds within the target and 68 above. Of those 91, 87 had at least as many completed worker candidates as missing images at sampling time. The candidate took 345 results during preparation over 87 steps. Two remaining holds were within the target and one was above. Both traces had complete demand data, with **202 steps above the target**. At candidate peak (step 176) the required estimate was 1,115.41 MiB: textures 860.87, geometry 75.55, targets 149.05 and frame buffers 29.94. Only 0.67 MiB of texture and geometry entries were reclaimable then, versus a peak of 779.17 MiB elsewhere. Additional binding-only backing at step 176 was 25.83 MiB. Peak tracked live allocation was 1,144.60 → 1,142.65 MiB. Reuploads increased from 332 / 459.84 MiB to 348 / 495.47 MiB. This pass reduced missed pictures; transfer volume and peak demand remain open.

The first scheduling pass (`i4lybw73`) still held 4, 13 and 6 steps. Earlier buffer writes and depth layout warming (`agy02ran`) left one first-step transparent pipeline hold in each of four trials. Resolving the warm layout from the actual target formats removed that miss in the final runs. The ordinary candidate's ten crossing-pass p95s ranged from 17.21 to 18.73 ms and the maximum was 21.76 ms. Control medians include held pictures that skipped rendering, so they understate the cost of drawing a complete frame.

Zanzibar passed all five ordinary pairs. At 896 MiB (`n5iz3gc6`) Sanctuary held 2/1 steps and Zanzibar 1/0; at 768 MiB (`nrs03thf`) Sanctuary held 0/1 and Zanzibar 1/1. Neither lower setting passed consistently. No claim of hard 1 GiB fit or platform-independent stall freedom.

`2ocm2tsy` (1 GiB) and `tdpw3r9f` (default, paired) each completed all seven kits and Sanctuary with no held pictures or turn frames over 33 ms. `scratch-compare-fk07zxno` passed all seven opening comparisons with a saved control renderer. The candidate additionally evicted and redrew each opening and Sanctuary's ruins, checking draw counts and pixels at the existing tolerance. Physical device memory and matched Sapien comparisons remain separate.

## Texture admission and simultaneous backing

Engine `4996c4ee` and `44479394`, control Baboon `ce43d714` / engine `9d01ab86`. Apple M5 Metal, 2460 × 1568. [Runner and metric definitions](measurements.md#crossing-memory). All figures below are logical MiB. OS footprint and driver allocations have different lifetimes.

**Why these changes.** In `eaf92011`, 191.14 of 495.47 MiB reuploaded after settle had been evicted before first visible use. Load hints now leave half the available texture room (up to 512 MiB) for the graph and opening camera, with half that reservation for images through 1 MiB. Once the graph is known, warm admission accounts for its targets and the spare LDR picture. Small feature images without a nearby mesh rank before large unranked images. Real draws retain full access. An earlier quarter-only policy (`g2sbbol7`) held a Zanzibar step in one of three runs, motivating the small-image priority.

**Backing.** On adapters with `VIEW_FORMATS`, a frame-local RGBA8 backing can have distinct linear and sRGB views for disjoint lifetimes. A later occupant must fully replace the previous contents. The graph excludes overlapping passes, raw copy endpoints, hooks, retained content and requested outputs. Fullscreen groups use view identity. The saving is 14.71 MiB when one full-size pair shares. Retained object/material rows and large heap capacities use smaller aligned steps. Authored per-instance UVs now occupy 512 KiB pages of whole rows; a larger row stays intact.

**Paired pressure captures** `65k7p2wj`, 1,024 MiB soft target, two pairs with both image and frame tracing. No missing demand samples.

| Metric | Control | Candidate |
|---|---:|---:|
| Sanctuary peak required | 1,115.66 / 1,118.35 | 1,096.45 / 1,096.20 |
| Sanctuary peak tracked live | 1,142.90 / 1,144.85 | 1,123.69 / 1,123.69 |
| Sanctuary above target, of 482 | 202 / 202 | 194 / 194 |
| Sanctuary whole-run texture uploads | 1,446.36 / 1,468.65 | 1,402.18 / 1,403.85 |
| Sanctuary post-settle reuploads | 488.01 / 510.88 | 452.42 / 454.08 |
| Of those, evicted before first use | 191.27 / 190.73 | 148.57 / 146.32 |
| Sanctuary instrumented holds | 4 / 2 | 2 / 1 |
| Zanzibar peak required | 702.13 / 702.13 | 681.24 / 681.24 |
| Zanzibar whole-run texture uploads | 1,087.59 / 1,109.35 | 898.14 / 900.14 |

At Sanctuary step 176, targets dropped 149.05 → 134.34, frame buffers 29.94 → 25.44 and protected geometry stayed 75.55. At Zanzibar's peak, protected geometry dropped 199.56 → 193.38; geometry creations after the first sample rose 0 → 2.38 MiB per trial. No Zanzibar texture reuploads or holds in those pairs. The vertex replay (`r8fmp0m0`) found every hypothetical 8 MiB page of Sanctuary's 37,866,752-byte vertex backing would be touched in 246 of 260 samples that used it. The second 8,939,072-byte backing used all proposed pages in 250 of 262. Dense pages stay unchanged.

**Seven kits.** `3bq40p6f`, default paired trace, peak required MiB control → candidate: CE 108.41 → 108.41, H2 112.22 → 112.32, H3 229.68 → 214.96, ODST 372.38 → 371.38, Reach Kiva 322.92 → 322.25, H4 329.84 → 314.13, Zanzibar 702.13 → 681.24, Sanctuary 1,115.41 → 1,096.45. Identical whole-run texture upload volume per route and zero reuploads across the default pairs. The candidate had no virtual audio underruns; one control recorded two.

`5ms0fr97`: five alternating ordinary pairs each on Zanzibar and Sanctuary, zero holds at 1 GiB. `atlw1zpj` and `fvy6fvxr`: full 1 GiB and default sweeps, each with 3,240 turn frames and 482 crossing steps; no holds or turns over 33 ms. In four more default pairs (`oq_byqd4`) median p95 ms was ODST 14.23 → 13.20, H4 9.28 → 8.98, Zanzibar 9.75 → 9.19 and Kiva 15.54 → 15.74. CPU and process peaks varied; no general timing claim. `scratch-compare-p9gz7xly` passed seven opening pixel comparisons against the saved renderer plus candidate redraws after eviction. Sanctuary's separate fog/imposter test passed on Metal. Other backends, actual hardware residency and remaining over-budget demand are open.

## Packed probes and cluster grouping

Engine `86b8e617` and `5fb10449` compared to Baboon `29b26a22` / engine `44479394`. Apple M5 Metal, 2460 × 1568. [Commands and counters](measurements.md#crossing-memory). Values are logical MiB; protected geometry measures the backing touched by a draw, while live allocation includes additional cached content.

**E5.** The source trace confirmed five-layer, single-level linear RGB565 vertex lighting in Valhalla, Zanzibar and Sanctuary. For verified direct loads on this binding, upload the two stored bytes as RG8 and reconstruct the original bit-replicated RGB8 in the vertex shader. A first version using float division differed by one ULP. The final `unpackUnorm4x8` path matched the decoder-expanded RGBA8 texture for all 65,536 words on the GPU, maximum RGB difference **0 ULP**. Packed images and shaders have distinct keys. Other consumers, stage overrides, changed layouts and unsupported shader uses retain the ordinary path. The CE RGB565 textures and H4-family occlusion maps remained expanded. `hqfin056` independently disabled packing: default Zanzibar texture demand went from 339.47 back to 347.83 and Sanctuary from 850.01 to 860.87. Whole-run default uploads dropped 11.09 on Sanctuary, 8.36 on Zanzibar and 0.97 on Valhalla.

**E6.** Offline replay on `r8fmp0m0` ordered meshes by first-half visibility and evaluated the second half. At 4 MiB per page, Sanctuary's main vertex backing averaged 36,878,235 → 27,219,631 protected bytes when touched, but every page was still required at peak. Zanzibar results varied across backings. The production groups come from the structure's clusters and instance buckets, with a common group for shared or unlisted meshes and at most 31 locality groups. Vertex bytes go directly into their final pages; indices, other streams, mesh order and draw ranges stay unchanged. The grouping is part of the form key.

The first 16 MiB threshold (`fesoes5b`, `eprb8jpm`) raised Zanzibar geometry creation during turns from 2.38 to 25.95, including a 22.16 MiB burst. It also added about 14 MiB of Sanctuary geometry uploads with unchanged peak geometry. The final policy groups imported base vertices only above one 64 MiB dense page. Under pressure, unranked warm textures can go before speculative geometry, which otherwise uploads synchronously. `9pesq940` disabled grouping with probes still packed: mean Zanzibar protected geometry rose from 160.27 to 193.54 and required backing at peak rose from 655.15 to 672.88. Total cached geometry can remain resident when room permits.

**Paired 1 GiB traces** (`7118moui`, two pairs each, full image and frame traces):

| Metric | Control | Candidate |
|---|---:|---:|
| Sanctuary peak required | 1,096.70 / 1,096.20 | 1,085.84 / 1,085.34 |
| Sanctuary peak tracked live | 1,123.94 / 1,123.69 | 1,113.08 / 1,112.83 |
| Sanctuary steps above target, of 482 | 195 / 194 | 190 / 190 |
| Sanctuary texture reuploads after settle | 440.23 / 460.50 | 432.74 / 427.26 |
| Sanctuary held steps | 2 / 2 | 2 / 1 |
| Zanzibar peak required | 681.24 / 681.24 | 655.15 / 655.15 |
| Zanzibar geometry created after first sample | 2.38 / 2.38 | 0 / 0 |
| Zanzibar whole-run texture uploads | 924.14 / 912.14 | 915.79 / 982.45 |

Zanzibar had zero held pictures and zero post-settle texture reuploads in both pairs. Its speculative traffic varied, including an increase in the second trial. The five ordinary 1 GiB pairs in `4d0mufsz` passed all Zanzibar runs; Sanctuary held one step in one run **on each build**. `gyf2oi6r` passed all seven turns at 1 GiB but the additional Sanctuary crossing held one step at 215. The 1 GiB gate remains open.

**Default checks.** `ebmt0i19` and `etfdyj6c` each passed eight routes on both builds, 3,240 turn frames plus 482 crossing steps per build. The detailed default candidate recorded zero texture reuploads after settle and no virtual audio underruns. CE, H2, H3, ODST and Kiva had unchanged peak required estimates in that pair. No general CPU or process-footprint improvement is claimed. `scratch-compare-dfpfr5nb` passed all seven opening comparisons and forced eviction redraws; the separate Sanctuary fog/imposter check passed. Other devices and matched Sapien frames remain unverified.

## Landed changes and remaining gates

| Scope | Changes | Remaining evidence or work |
|---|---|---|
| P1–P5, D1–D5 | Engine `aa3a8663` provides metadata and per-mesh reads with synthetic tests; the complete reader hydrates declared ranges for export. `af0034ef` bounds and validates shader disk work and excludes unsaved document inputs. App `ac71ef03` uses metadata for non-text listing facts. | No matching 360 blob set was available. Verify actual mesh upload, picking, source remount and export against matching content before routing live monolithic geometry through the selective path. New persistent geometry/texture caches need measured warm conversion costs, a format and invalidation tests. |
| E1–E7 | Engine `ca0b2ec9`, `b60fd837`, `d19cbf57`, `f5dcd492`: shared lightmap skims, direct loose offsets, classic bitmap gaps, fewer geometry copies, bounded texture worker reservations and ready jobs, texture inventory, single worker-pool initialization. | Quantify cancellation and transition peaks; measure pressure, reuse, paging, staging and CPU/GPU overlap. Driver-resident bytes and persistent geometry duplication remain unaccounted. |
| E8–E10 | Engine `57eabd75`, `b7830510`, `f5dcd492`: scratch targets, planner and visibility reuse, packed frame bindings, upload breakdown and a one-frame predecessor for gapless seams. See the audio lifecycle results above. | Verify motion and idle on each backend; measure codec scratch and physical output timing, resize and snapshot stress. |
| A1–A7, E11 | App `d04d7671`, `03a82f15`, `ac71ef03`: borrowed catalogue subsets, thumbnail cancellation, cheaper bulk jobs, live-data-aware undo accounting, search field filtering. CLI owns its source buffer. [Tool trace](tools.md) separates runtime from generator work. | Measure full refresh, scrolling, multi-pane edit/undo, recovery, canceled bulk jobs, application baseline and device recreation. Verify standalone tools and bindings independently. |
| V1–V5 | Paired and instrumented runners cover seven games. | Reconcile process and driver memory at matched times, ten-cycle lifecycle and pressure checks, matched Sapien captures, native Windows backend runs and console budgets. No console-equivalent memory claim. |
