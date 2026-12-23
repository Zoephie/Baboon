# Measuring MCC preview costs

### Allocation stacks on macOS

`python3 -B todo/efficiency/idle_stacks.py --binary BIN --route kiva --cycles 5` runs the release test binary with `MallocStackLogging=lite`. The test pauses at each `before_reopen` until the parent acknowledges it. The parent records native `malloc_history -allByCount` snapshots at idle 1, 2 and 5 in a new temporary folder. Allow several hundred MiB of disk space. Leave raw stacks local. Use `python3 -B todo/efficiency/idle_stacks.py --compare DIR/bycount2 DIR/bycount5 | rustfilt` to group by the last four frames, or pass `--depth N`. Compare the same process; mangled crate IDs can change between builds. The stack summaries can include VM mappings. Run ordinary memory and frame-time controls without stack logging.

### Upgrade, retirement and imposter checks

* `measure.py NEW --control OLD --same-path --upgrade --trace --repeat 2` shares fresh, per-route cache directories across distinct release test builds, in old/new/new/old order. Both must support the test folder overrides. `python3 -B todo/efficiency/check_upgrade.py FOLDER` checks the same-translator case. A translator version change requires a separate invalidation test.
* `measure.py BIN --trace --reopen 10 --natural-idle --idle 13 --zones 10` exercises repeated closes. Add `--reopen-delay 13` to wait through each grace period. `check_retirement.py FOLDER ...` checks tracked render ownership and reports idle samples. The app, kit, audio host, shader library and offscreen device can outlive a tab.
* `--memory-detail` records macOS all-zone malloc live bytes, reserved bytes and block count, plus the Metal device's current allocation. These overlap Rust and OS accounting. `--test-relief` issues one process-wide allocator pressure relief request in the test executable after the final natural idle sample; `after_relief` is an immediate follow-up. It never runs in a normal app.
* The seventh `world_cpu` slot counts imposter run rebuilds **inside** stage construction. `frame_costs.py` reports them separately. Set `BLAM_VERIFY_IMPOSTER_INDICES=1` for an additional full index comparison on every rebuild. Keep this off for timing.

### Frame costs and idle reopen

Use `--thread-cpu` on macOS or Linux and run `python3 -B todo/efficiency/frame_tails.py <folder>` on timed turns. `--threshold 25` changes the outlier cutoff in ms. Raw `caller` rows report UI, tessellation plus encoding, and the rest of the frame in caller CPU ns; then target setup, stage preparation and flush/accounting wall µs. `encode` wall time starts **after** tessellation. Worker CPU, descheduling and time blocked on synchronization cannot be distinguished by subtracting the CPU clock. Stage preparation includes binding and uploads. These timings overlap other columns. `wait` charges the preceding submission unless `--completed` serializes on the current one. `--stages` adds GPU queries and `--sustain` runs 24 turns per camera.

Same-binary paired diagnostics: `--serial-prepare` forces inline live preparation on the candidate. `--buffered-control` restores CPU staging for indices on the control with the same spare limits. `--cache-control shaders` or `--cache-control recipes` requires `--trace --repeat 2` or more. Trial zero seeds both roles in new, separate folders per route. Each subsequent control process starts with a fresh folder for the chosen cache. Both roles reuse their other cache. Use a binary built with these switches. For each process compare `settled.ms` in residency, `shader_from_disk`, `shader_translated`, `compiler_tables` and `compiler_work`. This measures the settled marker from trace start, including other loading work. Driver and OS caches remain uncontrolled.

`BLAM_FRAME_RESIDENCY=1 python3 -B todo/efficiency/measure.py <binary> --trace --natural-idle --idle 13 --reopen 1 --reopen-delay 13` advances app frames while closed before reopening and again after the final close. `python3 -B todo/efficiency/frame_costs.py <run-folder>` reports caller-thread allocations and mean elapsed microseconds per sampled frame, including zero-call frames. Worker allocations are excluded. The `stages` world phase differs from the renderer's `plan` and `prepare`.

`shader_work` is file checks, dependency list hits and three pairs of (calls, elapsed ns) for Gen3+ preprocessing, emission and reflection. `compiler_work` counts (calls, elapsed ns) for module creation and layout/link work across workers. Times can overlap. `after_settle` measures compiler work from first settle to end of motion. `reopens` reports deltas between `before_reopen` and `reopened`. Check translator versions and disk pack state before interpreting startup costs.

### Audio lifecycle

`audio.py` takes prebuilt release library **test** executables from Baboon and `blam-audio`. Use the test binary paths from Cargo, with the matching sibling engine. The runner uses `~/Halo` unless `--kits` is supplied and runs each title in a fresh process. It requires actual content for the selected recordings. All output goes to a new temporary folder.

```sh
cargo test --release --lib --no-run
cargo test --manifest-path ../blam-tags/Cargo.toml --release -p blam-audio --lib --no-run
python3 -B todo/efficiency/audio.py "$APP_TEST" "$AUDIO_TEST" --repeat 3
python3 -B todo/efficiency/audio.py "$APP_TEST" "$AUDIO_TEST" --control "$REFERENCE_TEST" --repeat 3
python3 -B todo/efficiency/measure.py "$APP_TEST" --trace --idle 13 --routes b30 h2 h3 odst kiva h4 h2amp sanctuary
```

For a paired comparison build the previous revision with just the
`BABOON_AUDIO_REFERENCE` block from `lifecycle_kit_tests.rs` added after
the cold preview. Keep its original engine pin. For each kit the reference
process writes the PCM to a new scratch file and the candidate compares
every sample and the exact end of file in 16 KiB blocks. The runner deletes
the reference after comparison. Do not distribute kit content. On macOS the
runner also collects `/usr/bin/time -l` peak RSS and peak footprint in bytes.
These peaks include the entire test process and the second load. Compare
the cold request time printed before the reference I/O, not total wall time.

Use the seven `BLAM_TEST_*` variables from `measure.py` pointing at each kit's `tags` directory for the engine's `cargo test --release -p blam-audio -- --ignored --nocapture --test-threads=1` in the engine checkout. Check that no kit was skipped. These include the seven `scene_kits` routes, the Reach seam check and external voice cases.

`encoded_once` is input delivered to the decoder for the first successful load: inline pieces, FMOD subsound extent or WEM payload. It excludes metadata, file cache behavior, setup tables, source identity reads and codec scratch. `pcm_bytes` is the shared cache reservation: allocated sample capacity for short recordings, at most eight 128 KiB pages for long ones. `backing_bytes` is the latter's complete private temporary file. Neither includes extra pages pinned by readers or OS file cache. `summary_bytes` counts the capacities of the waveform peak arrays. Open sets count library-owned lookup sets. The rotation trace records PCM, queued/running jobs and output-ring counters; its virtual reader has no hardware endpoint. An intentionally flushed endpoint in the separate primed transport benchmark expects one silent read.

For the paged trial use the previous `d5d3e2f5` test executable as the control; it already includes the probe. The runner checks every sample, EOF, backing length and zero paced misses. `cold_seek_us`, `stream_seek_us` and `reverse_seek_us` are waits **after** processing the command until the first frame is ready. They exclude device buffering and can overlap read-ahead already requested by the command. The continuous probe checks more than 2 MiB of source PCM at 1× around the 2 and 4 MiB boundaries and drains the middle as quickly as possible. Miss counts measure readiness before consuming each frame. Real-time callbacks cannot wait: a late page outputs a silent frame and holds the cursor.

Run from the Baboon checkout with a matching sibling engine. The two Python runners take **already-built** release test binaries. Use the executable paths printed by the following commands. The engine test binary must have `test-support` enabled to switch off scratch target reuse.

```sh
cargo test --release --lib --no-run
cargo test --manifest-path ../blam-tags/Cargo.toml --release -p blam-render --lib --features test-support --no-run
```

## Editor process

```sh
python3 todo/efficiency/measure.py "$APP_TEST" --trace
BABOON_READ_INTERVALS=1 python3 -B todo/efficiency/measure.py "$APP_TEST" --trace --reopen 1 --zones 1 --natural-idle --idle 13
python3 -B todo/efficiency/loads.py "$RESULTS"
python3 -B todo/efficiency/measure.py "$APP_TEST" --trace --load-threads 4
python3 todo/efficiency/measure.py "$APP_TEST" --routes kiva --trace --zones 10 --idle 60
python3 todo/efficiency/measure.py "$APP_TEST" --routes h3 --trace --reopen 10 --idle 60
python3 todo/efficiency/measure.py "$APP_TEST" --routes kiva h2amp --trace --size 1280x720
python3 todo/efficiency/measure.py "$APP_TEST" --routes h2amp --trace --budget 1024
BABOON_READ_INTERVALS=1 python3 todo/efficiency/measure.py "$APP_TEST" --routes h2 kiva --trace
BLAM_PROFILE_IMPOSTER_SPANS=1 python3 todo/efficiency/measure.py "$APP_TEST" --routes kiva --trace
BLAM_FRAME_RESIDENCY=1 BLAM_TRACE_WAITING_IMAGES=1 python3 todo/efficiency/measure.py "$APP_TEST" --routes h2amp sanctuary --trace --budget 1024
BLAM_FRAME_RESIDENCY=1 BLAM_PROFILE_VERTEX_PAGES=1 python3 -B todo/efficiency/measure.py "$APP_TEST" --trace --budget 1024 --routes h2amp sanctuary
python3 -B todo/efficiency/vertex_pages.py "$PRESSURE_RESULTS/sanctuary-0-candidate.log"
python3 -B todo/efficiency/vertex_pages.py "$PRESSURE_RESULTS/sanctuary-0-candidate.log" --co-visibility
BLAM_FRAME_RESIDENCY=1 BLAM_TRACE_WAITING_IMAGES=1 BLAM_EXPANDED_PROBES=1 python3 -B todo/efficiency/measure.py "$APP_TEST" --trace --routes h2amp sanctuary
BLAM_FRAME_RESIDENCY=1 BLAM_TRACE_WAITING_IMAGES=1 BLAM_DISTINCT_VERTEX_GROUPS=0 python3 -B todo/efficiency/measure.py "$APP_TEST" --trace --routes h2amp sanctuary
python3 todo/efficiency/texture_pressure.py "$PRESSURE_RESULTS"/*.log
python3 todo/efficiency/measure.py "$APP_TEST" --control "$BASE_TEST" --trace --same-path --repeat 2 --routes b30 h2 h3 odst kiva h4 h2amp sanctuary
python3 todo/efficiency/measure.py "$APP_TEST" --control "$BASE_TEST" --repeat 5
python3 todo/efficiency/summarize.py "$PAIRED_RESULTS"
python3 todo/efficiency/check_targets.py "$RENDER_TEST"
```

`loads.py` prints one JSON record per trial. `through_close_MiB` covers all whole, skim and range reads through the first close. `after_close_MiB` includes reopening and draining. `read_phase` totals are cumulative by file group and generation; a reread after reopening still counts against the first read. Use `--natural-idle` to skip the harness's forced CPU trim and observe real retirement. A binary that still forces a trim cannot be used for this flag. The ordinary control can still be compared through first close.

`--load-threads` controls the preview pool including its caller in test-support builds. `peak` counts outstanding extra grants, including borrowed slots while a parent waits; it cannot measure runnable cores or nested simulation workers. `load_hints` counts requests admitted, coalesced, or declined because a shard was busy, full or disconnected. It excludes required frame requests and mesh hints. Load instrumentation and read interval bookkeeping affect CPU time; keep timing controls separate.

### Crossing memory

Use both trace flags above and pass the resulting `.log` files to `texture_pressure.py`. Keep these traces separate from timings. `frame_storage` is sampled after each camera step. The `frame` ID joins the active binding requests (`image_event action=use`) to their backing sizes, even if first published later. `restore` means reuse of an existing texture through a live binding; `publish` after `evict` counts a new upload. Record the number of frames with incomplete demand. `h2amp` stops at the end of the first failed turn, while `sanctuary` runs two complete passes before its assertion.

For the release timing comparison run `python3 -B todo/efficiency/measure.py "$APP_TEST" --control "$BASE_TEST" --same-path --budget 1024 --repeat 5 --routes sanctuary h2amp` without either diagnostic flag. A separate `--trace` run records allocator and audio counters. The fully instrumented path also hashes each uploaded payload on its worker and logs image events. Keep all three results separate. Check `ok` and `holds` on every trial, including the control. Sanctuary's `frames` counts turn samples only and is always zero; its crossing has 482 steps.

- `held_steps` splits held pictures by required demand on that step. `reclaimable` includes unprotected cache texture and geometry bytes. Idle scratch is reported separately; live bindings can prolong the lifetime of an evicted entry. `sample_byte_totals` adds samples across time and can count the same allocation many times.
- `held_texture_waits` counts finished candidates at sampling time; these counts cannot establish that a particular key was ready at the draw gate. `late_texture_publications` counts results taken during draw preparation since settle. Its bytes follow worker charges, which can exceed logical GPU bytes. An early refill can publish before the final `use` event; compare `republishes_after_eviction` to measure transfer churn.
- `republish_by_gap` classifies a republished key by whether it had been used for a real draw **before eviction**, then by elapsed app frames from eviction through publication (1–8, 9–32, 33–120, later). Its counts reset at settle, preserving earlier use and eviction history. `texture_transfers.cache_bytes` covers the entire run and includes uploads that were never admitted.
- `dual_view_bytes` counts scratch rows using an alternate linear/sRGB view. Compare `graph` and `targets` against a control to confirm actual allocations displaced. `BLAM_PROFILE_VERTEX_PAGES=1` adds run-local buffer IDs and byte offsets to the log only, with no vertex data. The replay reports how many bytes smaller pages would protect on frames touching each large vertex backing. It rejects gaps and overlaps and never splits a mesh. It cannot predict eviction order, reload cost or draw time.
- `--co-visibility` orders whole mesh runs by the frames in which they occurred in the first half and evaluates that order on the second half. This estimates potential locality on a repeated path. The runtime uses authored BSP membership only. `BLAM_DISTINCT_VERTEX_GROUPS=0` disables it in a test-support build; `BLAM_EXPANDED_PROBES=1` independently selects the expanded probe path. Leave both variables unset for the production policy.
- `texture_transfers.stored_bitmap_inputs` groups `image_source` records by stored format and upload route. It counts level-zero source extents including all layers and repeated loads. `image_upload` separately reports actual GPU formats and logical bytes across mips. The shader diagnostic counts specialized stages and direct fetches. Run `cargo test --release -p blam-render --features test-support --lib packed_probe -- --nocapture` in the engine and verify the adapter and observed maximum RGB difference.

- `required` estimates the requested image bytes by key, current-frame protected geometry pages, frame buffers and targets less idle scratch. Whole pages can contain unused ranges. `graph` describes the target plan, overlapping `targets`. `uploads` is traffic.
- `live_estimate` counts cached textures, distinct additional backings held by persistent material groups, geometry, targets, frame buffers and completed GPU images waiting for publication. It excludes driver overhead, briefly retained groups and CPU storage. It does not establish a physical allocation peak.
- The ten `workers` slots are visible/warm backing reservations; queued input bytes/count; running input bytes/count; finished bytes/count; finished GPU backing bytes; and bytes logically evicted since the relevant queue callbacks were registered and still awaiting completion. Reservations overlap jobs. Finished totals charge the larger of source and backing per successful job. Eviction callbacks track submission completion, not physical destruction; those bytes can overlap still-bound images. A zero sample can miss work completed within the frame.
- `mesh_requested` unions the descriptor byte intervals of successful mesh lookups per backing. `mesh_backing` counts their complete GPU allocations. A draw can use a subset of a descriptor; preloads and zero fallbacks are outside this pair. `large_pages` lists `[requested, allocation]` pairs with more than 1 MiB unused, largest gap first. No buffer IDs or content are exported.
- `lanes` gives `[GPU capacity, aligned demand this turn]` for vertex, index, instance, uniform and storage uploads. The sixth pair is CPU staging capacity `[pending, recycled]`. `heaps` gives `[GPU capacity, addressable span, live bytes]` for static material, moving material, object and instance rows. `draw_other` reports additional vertex, index, uniform and storage backings outside these current heaps and upload handles. `buffer_breakdown` in `texture_pressure.py` reports each category's independent peaks plus the complete highest-buffer frame. Do not sum independent peaks.
- The paired runner uses a common launch path with `--same-path`. For another pair in reversed order, exchange the two executables and match the result roles by manifest hash. The runner separates worker stderr from normal JSON output unless chronological imposter logging is requested. Image events share stdout with frame markers in engine `16a5cc4d` and later. For untraced runs, the first phase can follow the Rust test name on the same line; reparse older `.log` files to include that frame.

### Texture transfers

`BLAM_TRACE_WAITING_IMAGES=1` also enables the `texture_transfers` section of `texture_pressure.py`. It covers the whole run including warm-up. The default-budget comparison should omit both diagnostic flags because the transfer trace hashes payloads and writes per-image events. The logs can contain local tag names.

- `image_direct` reports decoded bytes written into the final upload allocation for multipart images. Each byte previously passed through an additional CPU copy. This is cumulative traffic, not peak memory.
- `image_writes` counts logical source payload, separate subresources and actual calls to `Queue::write_texture` after combining consecutive layers. It includes direct users of the uploader outside the cache. No hardware bandwidth, physical allocation or driver padding is inferred.
- `image_upload` records successful cache texture creation before publication. `cache_repeat_bytes` counts subsequent uploads of the same key. A result can be discarded before publication. `cache_unused_bytes` means no traced visible request for that key on this route. Content fingerprints only flag possible duplication; they do not establish identity and never determine cache hits.

`measure.py` defaults to `~/Halo/<game>_mcc/tags`; pass `--kits` for the directory containing the kits. The editor harness expects `BLAM_TEST_*` overrides to point to tag directories. The engine comparison expects kit roots. Both programs print a unique temporary results folder. Keep those folders local: they can contain paths or kit images. Do not point output at the original baseline.

- The default routes are b30, Old Mombasa, Guardian, sc100, Kiva, Valhalla and Zanzibar. Also try `--routes bridge sanctuary m10_walk voi m020`. The first two check moving through the map. `m10_walk` performs pixel readbacks at 2460 × 1568. Those three special routes do not emit the ordinary 60-frame cycle series.
- One process per route and role. Use the same machine, power mode, refresh load, kit content, fixed test camera and simulation settings. The first run starts with an empty pipeline recipe directory, reused on subsequent trials for that role and route. System, shader and filesystem caches may already be warm. The runner records executable SHA-256 and adapter information. Record revisions and kit versions alongside results.
- A control predating the new harness supports only ordinary, default-size trials. For clean timing use `--repeat 5` without `--trace` and avoid concurrent builds and GPU workloads. Alternate order to reduce drift. Compare per-run medians and tails, the worst sample, counts over 33 ms and all held frames. Zero holds can coexist with visible stutter.
- With `--trace`, the test allocator tracks net requested Rust bytes since tracing started, including workers. It can count a free for storage allocated before tracing. It excludes foreign libraries and allocator slack. The atomics, logging, and driver queries can change timings. `process_sample` captures a point about every 50 ms independently of phase markers; shorter peaks can be missed. On macOS `footprint` and `rss` are process samples; `/usr/bin/time -l` also records high-water values. `disk_read` and `disk_write` count kernel-reported disk I/O; they need not match logical reads. Windows uses working set and private commit, Linux uses `VmRSS`. Compare like OS metrics only.
- `whole_bytes`, `skim_bytes` and `range_bytes` count logical reads cumulatively at instrumented loose-tag entry points. Skims include the window's read-ahead and seeks, excluding the preliminary format probe. Verified CE/H2 bitmap skims can seek over data. Other classic skims still read full tags and count as whole reads. The simulation's `load_activity` lines count requests, including reuse. The job's `form_bytes_estimated` can count shared storage many times.
- `raw_bytes` and `form_bytes` describe strong cache entries only. `scene` lists visible-world definitions and backing lengths deduplicated by address and length, attributed to their first consumer. The same bytes can appear in multiple views of this accounting. Scene lengths exclude spare capacity.
- `gpu_estimate` sums logical textures, meshes, frame targets and frame buffers. `pooled_targets` is included. Reclaimable resources are unused by the current app frame when sampled. They might be needed on the very next turn. Driver allocated/reserved totals appear only where the backend reports them. On unified memory never add GPU estimates to process footprint.
- `closed` follows four harness UI frames after closing the document. `trimmed` additionally drops the raw and runtime-form tables' unneeded strong references. The idle option then advances UI frames at 10 Hz for the requested wall time. The kit, app, offscreen surface, editor and shader library remain alive. A remaining process footprint alone cannot establish a leak.
- `--budget` affects only the renderer's caches and frame resources. In-use resources stay protected even if the working set exceeds the chosen value. Look for repeated insert/evict cycles, pending work and held frames. A passing budget trial does not establish a total process limit.
- `check_targets.py` uses the engine's kit golden comparator. It first captures a separate-texture reference with `BLAM_DISTINCT_TARGETS=1`, then compares the normal path in a fresh process using the same build. This tests the effect of sharing. Matched Sapien captures remain a separate requirement.
- With tracing, `uploads` reports ring payloads per cycle; the final three fields break down planned index bytes before padding. They are already represented in `frame_indices`. `queue_writes` counts calls. `texture_requested` sums distinct currently held backing textures with a visible or synchronous key request since the beginning of the run. A request does not establish that the GPU sampled that texture. Transitions and reopen cycles can reuse the same keys.
- Diagnostic controls for the test binary: `BLAM_WARM_BOUND_ONLY=1` removes all-material image enumeration. `BLAM_CAMERA_IMAGES=1` additionally uses placeholders for **unsubmitted warm mesh bindings only**. Real draws still wait for their requested resources. Keep both off for ordinary runs. Held pictures, misses or first-use spikes during these experiments are failures to investigate.
