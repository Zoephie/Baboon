# Efficiency work log

The [checklist](README.md) is the acceptance contract. A change in this log closes only the checks it demonstrates. Earlier per-game notes describe the sources at the time of inspection; use the revisions below when locating later changes.

## What is now established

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

## Landed changes and remaining gates

| Scope | Changes | Remaining evidence or work |
|---|---|---|
| P1–P5, D1–D5 | Engine `aa3a8663` provides metadata and per-mesh reads with synthetic tests; the complete reader hydrates declared ranges for export. `af0034ef` bounds and validates shader disk work and excludes unsaved document inputs. App `ac71ef03` uses metadata for non-text listing facts. | No matching 360 blob set was available. Verify actual mesh upload, picking, source remount and export against matching content before routing live monolithic geometry through the selective path. New persistent geometry/texture caches need measured warm conversion costs, a format and invalidation tests. |
| E1–E7 | Engine `ca0b2ec9`, `b60fd837`, `d19cbf57`, `f5dcd492`: shared lightmap skims, direct loose offsets, classic bitmap gaps, fewer geometry copies, bounded texture worker reservations and ready jobs, texture inventory, single worker-pool initialization. | Quantify cancellation and transition peaks; measure pressure, reuse, paging, staging and CPU/GPU overlap. Driver-resident bytes and persistent geometry duplication remain unaccounted. |
| E8–E10 | Engine `57eabd75`, `b7830510`, `f5dcd492`: scratch targets, planner and visibility reuse, packed frame bindings, upload breakdown and a one-frame predecessor for gapless seams. | Verify motion and idle on each backend; test long sound streams, seek and callback behavior, resize and snapshot stress. |
| A1–A7, E11 | App `d04d7671`, `03a82f15`, `ac71ef03`: borrowed catalogue subsets, thumbnail cancellation, cheaper bulk jobs, live-data-aware undo accounting, search field filtering. CLI owns its source buffer. [Tool trace](tools.md) separates runtime from generator work. | Measure full refresh, scrolling, multi-pane edit/undo, recovery, canceled bulk jobs, application baseline and device recreation. Verify standalone tools and bindings independently. |
| V1–V5 | Paired and instrumented runners cover seven games. | Reconcile process and driver memory at matched times, ten-cycle lifecycle and pressure checks, matched Sapien captures, native Windows backend runs and console budgets. No console-equivalent memory claim. |
