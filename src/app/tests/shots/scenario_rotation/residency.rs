//! Opt-in measurements outside the timed frame loop. Each run gets a fresh
//! process. Compare timings with a control run: allocator accounting adds
//! contention between workers.
use super::{Harness, Instant, PageOf, Window, drawn, host, is_whole, report};
use crate::app::tests::counting_alloc;
use blam_tags::tag_file_backends::read_stats;
use std::sync::{Arc, Weak};

mod process;

struct Owners {
    assets: Weak<blam_render::render::render_world::LevelAssets>,
    level: Weak<blam_sim::scenario::scenario_zone_state::LoadedLevel>,
}

pub(super) struct Trace {
    start: Instant,
    enabled: bool,
    intervals: bool,
    pressure: bool,
    budget: Option<u64>,
    owners: Vec<Owners>,
    gate: Option<(u64, bool, bool, bool, bool, bool)>,
    _samples: Option<process::Samples>,
}

impl Drop for Trace {
    fn drop(&mut self) {
        if self.intervals {
            let totals = read_stats::stop_interval_tracking();
            println!("read_intervals {}", serde_json::to_string(&totals).unwrap());
        }
    }
}

impl Trace {
    pub(super) fn begin_frame(&self) {
        if self.enabled {
            blam_render::render::render_world::frame_profile::begin(|| counting_alloc::ALLOCATIONS.get());
        }
    }
    pub(super) fn new() -> Self {
        let enabled = std::env::var_os("BABOON_RESIDENCY").is_some();
        let intervals = enabled && std::env::var_os("BABOON_READ_INTERVALS").is_some();
        if intervals {
            read_stats::start_interval_tracking();
        }
        if enabled {
            counting_alloc::start_byte_trace();
        }
        let budget = std::env::var("BABOON_GPU_MIB").ok().map(|s| {
            s.parse::<u64>().ok().and_then(|n| n.checked_mul(1 << 20)).expect("GPU budget in MiB")
        });
        let start = Instant::now();
        let pressure = enabled && std::env::var_os("BLAM_FRAME_RESIDENCY").is_some_and(|value| value == "1");
        Self { start, enabled, intervals, pressure, budget, gate: None, owners: Vec::new(), _samples: enabled.then(|| process::Samples::start(start)) }
    }

    pub(super) fn frame(&self, h: &Harness, page: &PageOf, pass: usize, step: usize) {
        if self.enabled {
            let samples = blam_render::render::render_world::frame_profile::end();
            println!("world_cpu {samples:?}");
        }
        if !self.pressure {
            return;
        }
        let (held, waiting, graph, uploads, dual_views) = report(h, page, |view| {
            let stats = &view.stats;
            (stats.picture_held, stats.waiting_textures, stats.targets_bytes, stats.bytes_uploaded, stats.dual_view_bytes)
        });
        let sample = host(&h.ctx).and_then(|host| host.with_viewport(|v| v.frame_pressure())).expect("live viewport");
        let g = sample.residency;
        let [used, unused, created, retired] = sample.geometry;
        for (id, spans) in &sample.ranges.large_ranges {
            println!("mesh_spans {}", serde_json::json!({"id": format!("{id:?}"), "frame": sample.frame, "ranges": spans}));
        }
        println!("frame_storage {}", serde_json::json!({
            "frame": sample.frame, "pass": pass, "step": step, "held": held, "waiting": waiting, "budget": g.budget,
            "textures": g.held.textures, "texture_protected": g.held.textures - g.textures_reclaimable,
            "evicted": g.textures_evicted_bytes, "bound_only": sample.bound_only,
            "geometry": g.held.meshes, "geometry_used": used, "geometry_unused": unused,
            "geometry_created": created, "geometry_retired": retired,
            "targets": g.held.targets, "graph": graph, "idle_scratch": sample.idle_scratch,
            "dual_view_bytes": dual_views,
            "buffers": g.held.buffers, "uploads": uploads, "workers": sample.workers,
            "lanes": sample.lanes, "heaps": sample.heaps, "draw_other": sample.other,
            "mesh_requested": sample.ranges.requested_bytes, "mesh_backing": sample.ranges.backing_bytes,
            "largest_slack": sample.ranges.largest_slack_bytes,
            "large_pages": sample.ranges.large_slack_pages.iter().map(|(_, used, size)| [used, size]).collect::<Vec<_>>(),
        }));
    }

    pub(super) fn gate(&mut self, h: &Harness, page: &PageOf) {
        if !self.enabled {
            return;
        }
        let (world, gate) = report(h, page, |r| (r.world.map_or(0, |id| id.get()), r.gate));
        let state = (world, gate.warmed, gate.settled, gate.shown, gate.pipelines_pending == 0, gate.textures_pending == 0);
        if self.gate.replace(state) == Some(state) {
            return;
        }
        println!("gate {}", serde_json::json!({
            "ms": self.start.elapsed().as_millis(), "world": world, "frames": gate.frames,
            "warm": gate.warmed, "exposure": gate.settled, "shown": gate.shown,
            "pipelines": gate.pipelines_pending, "textures": gate.textures_pending,
        }));
    }

    pub(super) fn configure(&mut self, h: &Harness) {
        if let Some(bytes) = self.budget
            && host(&h.ctx).and_then(|host| host.with_viewport_mut(|gpu| gpu.fix_budget(bytes))).is_some()
        {
            self.budget = None;
        }
    }

    pub(super) fn mark(&self, h: &Harness, phase: &str) {
        if !self.enabled {
            return;
        }
        let ms = self.start.elapsed().as_millis();
        let (rust, rust_peak) = counting_alloc::requested_bytes();
        let gpu = host(&h.ctx).and_then(|host| host.with_viewport(|v| v.residency())).unwrap_or_default();
        let b = gpu.held;
        let requested = matches!(phase, "settled" | "drained" | "zone0" | "zone5")
            .then(|| host(&h.ctx).and_then(|host| host.with_viewport(|v| v.texture_allocations(0).requested_bytes))).flatten();
        let [whole, whole_bytes, skims, skim_bytes, seeks, ranges, range_bytes] =
            blam_tags::tag_file_backends::read_stats::snapshot();
        let raw = crate::core::source::store::instances().stats();
        let forms = crate::core::source::store::forms().stats();
        let [layout_hits, layout_parses, layout_wait_hits, layout_bytes] =
            blam_tags::tag_files::single_tag_file_layout::shared_layout_stats();
        let shaders = host(&h.ctx).map(|host| host.shaders().stats()).unwrap_or_default();
        let audio = h.app.audio.benchmark_media();
        let (pcm, (underruns, missing_frames, ready_frames)) = h.app.audio.benchmark_pressure();
        let mut row = serde_json::json!({
            "texture_requested": requested,
            "modules": gpu.modules, "module_source_bytes": gpu.module_source_bytes,
            "compiler_tables": gpu.compiler_tables,
            "compiler_work": gpu.compiler_work,
            "shader_work": blam_shade::shader_library::shader_work(),
            "spare_picture_bytes": gpu.spare_picture_bytes,
            "pcm_bytes": audio.cached_bytes, "pcm_pinned": audio.pinned, "pcm_pending": audio.pending,
            "pcm_evictions": audio.evictions, "pcm_decodes": audio.decodes,
            "pcm_pinned_bytes": pcm.pinned_bytes, "pcm_peak_bytes": pcm.peak_bytes,
            "audio_encoded_bytes": pcm.encoded_bytes, "audio_fmod_sets": pcm.fmod_sets, "audio_package_sets": pcm.package_sets,
            "pcm_queued": pcm.queued, "pcm_running": pcm.running, "pcm_peak_jobs": pcm.peak_jobs,
            "pcm_cancelled": pcm.cancelled, "pcm_discarded": pcm.discarded, "pcm_deferred": pcm.deferred,
            "audio_underruns": underruns, "audio_missing_frames": missing_frames, "audio_ready_frames": ready_frames,
            "live_assets": self.owners.iter().filter(|o| o.assets.strong_count() > 0).count(),
            "live_levels": self.owners.iter().filter(|o| o.level.strong_count() > 0).count(),
            "shader_texts": shaders.texts, "shader_bytes": shaders.text_bytes, "shader_translated": shaders.translated,
            "shader_from_memory": shaders.from_memory, "shader_from_disk": shaders.from_disk,
            "parsed": raw.parsed, "shared": raw.shared, "raw_kept": raw.kept, "raw_bytes": raw.kept_bytes,
            "built": forms.built, "served": forms.served, "forms_kept": forms.kept, "form_bytes": forms.kept_bytes,
            "layout_hits": layout_hits, "layout_parses": layout_parses, "layout_wait_hits": layout_wait_hits,
            "layout_bytes": layout_bytes,
            "whole": whole, "whole_bytes": whole_bytes, "skims": skims, "skim_bytes": skim_bytes,
            "skim_seeks": seeks, "ranges": ranges, "range_bytes": range_bytes,
            "phase": phase, "ms": ms, "rust_net": rust, "rust_peak": rust_peak,
            "budget": gpu.budget, "gpu_estimate": b.total(), "textures": b.textures,
            "geometry": b.meshes, "targets": b.targets, "frame_buffers": b.buffers,
            "pooled_targets": gpu.pooled_targets, "views": gpu.views,
            "texture_count": gpu.textures, "texture_pending": gpu.textures_pending,
            "texture_reclaimable": gpu.textures_reclaimable, "texture_evicted": gpu.textures_evicted_bytes,
            "texture_inserts": gpu.textures_inserted, "geometry_count": gpu.geometry_buffers,
            "geometry_created": gpu.geometry_created, "geometry_reclaimable": gpu.geometry_reclaimable,
            "mesh_queue": gpu.meshes_queued, "pipelines": gpu.pipelines, "pipeline_pending": gpu.pipelines_pending,
        });
        if let Some(device) = h.recording.as_ref().and_then(|r| r.wgpu.as_ref()).map(|s| &s.device)
            && let Some(report) = device.generate_allocator_report()
        {
            row["driver_allocated"] = report.total_allocated_bytes.into();
            row["driver_reserved"] = report.total_reserved_bytes.into();
        }
        #[cfg(target_os = "macos")]
        if std::env::var_os("BABOON_MEMORY_DETAIL").is_some() {
            // SAFETY: malloc.h specifies a null zone for aggregate
            // statistics and fills the caller-owned output structure.
            let stats = unsafe {
                let mut stats = std::mem::MaybeUninit::<libc::malloc_statistics_t>::zeroed();
                libc::malloc_zone_statistics(std::ptr::null_mut(), stats.as_mut_ptr());
                stats.assume_init()
            };
            row["malloc_live"] = stats.size_in_use.into();
            row["malloc_reserved"] = stats.size_allocated.into();
            row["malloc_blocks"] = stats.blocks_in_use.into();
            row["metal_allocated"] = host(&h.ctx).and_then(|host| host.gpu().metal_allocated()).into();
        }
        process::sample(self.start).add_to(&mut row);
        println!("residency {row}");
        if self.intervals && matches!(phase, "drained" | "zone0" | "zone5" | "closed" | "reopened" | "idle") {
            println!("read_phase {}", serde_json::json!({
                "ms": ms, "phase": phase, "by_kind": read_stats::interval_kinds(),
            }));
        }
    }

    pub(super) fn world(&mut self, h: &Harness, page: &PageOf) {
        if !self.enabled {
            return;
        }
        let loaded = page.of(h).level.as_ref().unwrap().shown.as_ref().unwrap();
        let world = &loaded.world;
        let assets = Arc::downgrade(&world.assets);
        if self.owners.iter().any(|seen| seen.assets.ptr_eq(&assets)) {
            return;
        }
        self.owners.push(Owners { assets, level: loaded.level.as_ref().map(Arc::downgrade).unwrap_or_default() });
        if let Some(report) = host(&h.ctx).and_then(|host| host.with_viewport(|v| v.texture_allocations(10))) {
            let top: Vec<_> = report.top.iter().map(|a| serde_json::json!({
                "bytes": a.bytes, "format": format!("{:?}", a.format),
                "size": [a.size.width, a.size.height, a.size.depth_or_array_layers],
                "mips": a.mips, "reclaimable": a.reclaimable, "requested": a.requested, "sources": format!("{:?}", a.sources),
            })).collect();
            println!("textures {}", serde_json::json!({
                "count": report.allocation_count, "bytes": report.total_bytes,
                "reclaimable": report.reclaimable_bytes, "top": top,
            }));
        }
        // Count each shared backing once across meshes, including when two
        // distinct buffer IDs wrap the same Arc. Length excludes spare capacity.
        let mut seen = std::collections::HashSet::new();
        let trace_pages = self.pressure && std::env::var_os("BLAM_PROFILE_VERTEX_PAGES").is_some_and(|v| v == "1");
        let mut pages = std::collections::BTreeMap::new();
        let mut bytes = [0usize; 3];
        for entry in world.assets.meshes.iter() {
            let mesh = &entry.desc;
            if trace_pages && mesh.vertices.buffer.bytes().len() > 1 << 20 && !mesh.vertices.bytes().is_empty() {
                let v = &mesh.vertices;
                let (_, runs) = pages.entry(v.buffer.id()).or_insert_with(|| (v.buffer.bytes().len(), std::collections::BTreeSet::new()));
                runs.insert([u64::from(v.offset), u64::from(v.offset) + u64::from(v.len)]);
            }
            let streams = mesh.streams.iter().filter_map(|s| s.data.as_ref().map(|v| (2, &v.buffer)));
            for (kind, buffer) in [(0, &mesh.vertices.buffer), (1, &mesh.indices.buffer)].into_iter().chain(streams) {
                let data = buffer.bytes();
                if !data.is_empty() && seen.insert((data.as_ptr(), data.len())) {
                    bytes[kind] += data.len();
                }
            }
        }
        for (id, (bytes, runs)) in pages {
            println!("mesh_page {}", serde_json::json!({"id": format!("{id:?}"), "bytes": bytes, "ranges": runs}));
        }
        println!("scene {}", serde_json::json!({
            "tags": loaded.reads.len(),
            "steps_ms": loaded.steps.iter().map(|(s, d)| (*s, d.as_secs_f64() * 1000.0)).collect::<Vec<_>>(),
            "meshes": world.assets.meshes.len(), "instances": world.instances.len(),
            "materials": world.assets.materials.len(), "backings": seen.len(),
            "vertices": bytes[0], "indices": bytes[1], "streams": bytes[2],
        }));
    }

    pub(super) fn close(&mut self, h: &mut Harness, page: &PageOf, tab: &str) {
        assert!(self.budget.is_none(), "test GPU budget was never applied");
        if !self.enabled {
            return;
        }
        self.mark(h, "drained");
        assert_eq!(h.app.model.active_kit_id(), page.kit);
        h.app.close_tab_without_history(&page.key);
        h.idle(4);
        self.mark(h, "closed");
        let cycles = std::env::var("BABOON_REOPEN").map_or(0usize, |s| s.parse().expect("reopen count"));
        for _ in 0..cycles {
            if let Ok(seconds) = std::env::var("BABOON_REOPEN_DELAY") {
                Self::wait_idle(h, &seconds);
                self.mark(h, "before_reopen");
                #[cfg(target_os = "macos")]
                if std::env::var_os("BABOON_STACK_BARRIER").is_some() {
                    // The profiling parent reads the idle marker, takes
                    // a live heap snapshot, then lets this test continue.
                    use std::io::Write as _;
                    std::io::stdout().flush().unwrap();
                    let mut reply = String::new();
                    std::io::stdin().read_line(&mut reply).unwrap();
                    assert_eq!(reply.trim(), "next", "allocation profiler disconnected");
                }
            }
            h.app.select_entry(page.key.clone(), &h.ctx.clone());
            let start = Instant::now();
            let mut opened = false;
            while drawn(h, page).is_none() {
                h.frame(Vec::new());
                if !opened && h.painted.iter().any(|s| s == tab) {
                    h.click(tab, 0);
                    opened = true;
                }
                assert!(start.elapsed().as_secs() < 180, "reopening the level");
            }
            let mut window = Window::new(h);
            loop {
                window.frame(h, vec![]);
                self.gate(h, page);
                if report(h, page, is_whole) {
                    break;
                }
                assert!(start.elapsed().as_secs() < 240, "presenting the reopened level");
            }
            window.finish();
            self.world(h, page);
            self.mark(h, "reopened");
            drop(window);
            h.app.close_tab_without_history(&page.key);
            h.idle(4);
            self.mark(h, "closed");
        }
        if std::env::var_os("BABOON_NATURAL_IDLE").is_none() {
            crate::core::source::store::forms().trim(0);
            crate::core::source::store::instances().trim(0);
            self.mark(h, "trimmed");
        }
        if std::env::var_os("BABOON_TRIM_MODULES").is_some() && let Some(host) = host(&h.ctx) {
            host.with_viewport(|v| v.trim_modules());
            self.mark(h, "modules_trimmed");
            host.shaders().trim(0);
            self.mark(h, "shader_text_trimmed");
        }
        if let Ok(seconds) = std::env::var("BABOON_IDLE_SECONDS") {
            Self::wait_idle(h, &seconds);
            self.mark(h, "idle");
            #[cfg(target_os = "macos")]
            if std::env::var_os("BABOON_TEST_RELIEF").is_some() {
                unsafe extern "C" {
                    fn malloc_zone_pressure_relief(zone: *mut libc::malloc_zone_t, goal: usize) -> usize;
                }
                let start = Instant::now();
                // SAFETY: as documented in malloc/malloc.h, null and zero
                // request maximal relief from all zones in this test process.
                let bytes = unsafe { malloc_zone_pressure_relief(std::ptr::null_mut(), 0) };
                println!("relief {}", serde_json::json!({"bytes":bytes, "us":start.elapsed().as_micros()}));
                self.mark(h, "after_relief");
            }
        }
    }

    fn wait_idle(h: &mut Harness, seconds: &str) {
        let until = Instant::now() + std::time::Duration::from_secs(seconds.parse().unwrap());
        while Instant::now() < until {
            std::thread::sleep(std::time::Duration::from_millis(100));
            h.frame(Vec::new());
        }
    }
}
