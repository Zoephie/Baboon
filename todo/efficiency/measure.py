"""Run already-built editor tests, one process per trial. Uses only Python's stdlib."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import platform
import re
import shutil
import statistics
import subprocess
import sys
import tempfile
import time


ROOT = Path(__file__).resolve().parents[2]
KITS = dict(HCEEK="haloce", H2EK="halo2", H3EK="halo3", ODSTEK="halo3odst",
            HREK="haloreach", H4EK="halo4", H2AEK="halo2amp")
TEST = "app::tests::shots::scenario_rotation::scenario_rotation_frame_cost"
ROUTES = ["b30", "h2", "h3", "odst", "kiva", "h4", "h2amp"]


def identity(exe):
    digest = hashlib.sha256()
    with exe.open("rb") as binary:
        for block in iter(lambda: binary.read(1 << 20), b""):
            digest.update(block)
    return digest.hexdigest()


def parse(text):
    lines = text.splitlines()
    # With tracing off, libtest prints its test prefix on the same line
    # as the first phase. Preserve step zero in both modes.
    frames = [line.removeprefix(f"test {TEST} ... ").split() for line in lines
              if line.startswith(("phase ", f"test {TEST} ... phase "))]
    times = sorted(float(row[-1]) for row in frames)
    report = {"frames": len(times)}
    if times:
        report.update(median=statistics.median(times), p95=times[math.ceil(.95 * len(times)) - 1],
                      p99=times[math.ceil(.99 * len(times)) - 1], worst=times[-1],
                      over33=sum(t > 33 for t in times),
                      upload_bytes=sum(int(row[-9]) for row in frames))
    for metric in ["maximum resident set size", "peak memory footprint"]:
        match = re.search(r"(\d+)\s+" + metric, text)
        if match:
            report[metric] = int(match[1])
    usage = re.search(r"(?m)^\s*([\d.]+) real\s+([\d.]+) user\s+([\d.]+) sys\s*$", text)
    if usage:
        report["cpu_user_s"] = float(usage[2])
        report["cpu_system_s"] = float(usage[3])
    for label in ["residency", "scene", "textures", "process_sample", "gate", "frame_storage", "load_workers", "load_hints", "read_phase", "relief"]:
        report[label] = [json.loads(line.split(label + " ", 1)[1])
                         for line in lines if label + " {" in line]
    for line in lines:
        if line.startswith("read_intervals "):
            report["read_kinds"] = json.loads(line.partition(" ")[2])["by_kind"]
    report["holds"] = sum(int(n) for n in re.findall(r"\bheld=(\d+)", text)) + text.count("held=true")
    # The Sanctuary assertion counts every stalled frame, including waits
    # where no previous picture was held. Use its total without double counting.
    crossing = re.search(
        r"(?m)^assertion `left == right` failed: Sanctuary crossing stalled\n[ \t]+left: (\d+)$",
        text,
    )
    if crossing:
        report["holds"] = int(crossing[1])
    report["adapter"] = next((s.split("Graphics adapter", 1)[1] for s in lines if "Graphics adapter" in s), None)
    report["jobs"] = re.findall(r"load_activity success=\w+ TagLoadStats \{[^{}]+\}", text)
    report["world_cpu"] = [json.loads(line[10:]) for line in lines if line.startswith("world_cpu [")]
    fields = "draw_uniforms view_uniforms material_uniforms object_uniforms instance_rows frame_indices screen vertices indices instance_stream uniforms storage kept queue_writes view_indices effect_indices joined_indices".split()
    report["uploads"] = [dict(zip(fields, json.loads(s[8:]))) for s in lines if s.startswith("uploads [")]
    return report


def trial(args, folder, exe, role, route, index):
    name = f"{route}-{index}-{role}"
    env = os.environ.copy()
    env.pop("BABOON_STACK_BARRIER", None)
    env.pop("BABOON_MEMORY_DETAIL", None)
    env.pop("BABOON_TEST_RELIEF", None)
    if args.test_relief:
        env["BABOON_TEST_RELIEF"] = "1"
    if args.memory_detail:
        env["BABOON_MEMORY_DETAIL"] = "1"
    env.pop("BLAM_BUFFER_FRAME_INDICES", None)
    env.pop("BLAM_SERIAL_PREPARE", None)
    if args.serial_prepare and role == "candidate":
        env["BLAM_SERIAL_PREPARE"] = "1"
    if args.buffered_control and role == "control":
        env["BLAM_BUFFER_FRAME_INDICES"] = "1"
    for key in list(env):
        if key.startswith("BABOON_ROTATION") or key in {
            "BABOON_LOAD_TIMING", "BABOON_RESIDENCY", "BABOON_GPU_MIB", "BABOON_IDLE_SECONDS", "BABOON_ZONE_REPEATS",
            "BABOON_REOPEN", "BABOON_REOPEN_DELAY", "BLAM_PROFILE_UPLOADS", "BABOON_MAX_RANGE_MIB", "BABOON_NATURAL_IDLE", "BABOON_LOAD_THREADS"
        }:
            del env[key]
    for key, kit in KITS.items():
        env.setdefault("BLAM_TEST_" + key, str(args.kits / (kit + "_mcc") / "tags"))
    env.update(BABOON_ROTATION=route, BABOON_ROTATION_PROFILE="1",
               BABOON_ROTATION_SIZE=args.size,
               BABOON_TEST_PIPELINE_DIR=str(folder / "pipelines" / role / route))
    env.pop("BABOON_TEST_SHADER_DIR", None)
    if args.cache_control:
        for kind, key in [("shaders", "BABOON_TEST_SHADER_DIR"), ("recipes", "BABOON_TEST_PIPELINE_DIR")]:
            cold = role == "control" and kind == args.cache_control
            env[key] = str(folder / kind / role / route / (str(index) if cold else "reuse"))
    if args.upgrade:
        env["BABOON_TEST_PIPELINE_DIR"] = str(folder / "recipes" / route)
        env["BABOON_TEST_SHADER_DIR"] = str(folder / "shaders" / route)
    if args.trace:
        env.update(BABOON_RESIDENCY="1", BLAM_PROFILE_UPLOADS="1", BABOON_IDLE_SECONDS=str(args.idle),
                   BABOON_REOPEN=str(args.reopen))
    if args.natural_idle:
        env["BABOON_NATURAL_IDLE"] = "1"
    if args.reopen_delay:
        env["BABOON_REOPEN_DELAY"] = str(args.reopen_delay)
    for option in ("completed", "stages", "sustain", "thread_cpu"):
        if getattr(args, option):
            env["BABOON_ROTATION_" + option.upper()] = "1"
    if args.load_threads:
        env["BABOON_LOAD_THREADS"] = str(args.load_threads)
    if args.budget is not None:
        env["BABOON_GPU_MIB"] = str(args.budget)
        env["BABOON_MAX_RANGE_MIB"] = str(args.max_range_mib)
    if route == "kiva":
        env["BABOON_ZONE_REPEATS"] = str(args.zones)
    command = [str(exe), "--ignored", "--exact", TEST, "--test-threads=1", "--nocapture"]
    if sys.platform == "darwin":
        command[:0] = ["/usr/bin/time", "-l"]
    log = folder / (name + ".log")
    start = time.monotonic()
    # Worker diagnostics on stderr can split a single stdout JSON record
    # mid-number. Image timeline events share stdout with frame markers.
    timeline = env.get("BLAM_PROFILE_IMPOSTER_SPANS") == "1"
    with log.open("wb") as output, tempfile.TemporaryFile(dir=folder) as diagnostics:
        result = subprocess.run(command, cwd=ROOT, env=env, stdout=output,
                                stderr=subprocess.STDOUT if timeline else diagnostics,
                                timeout=600 + args.idle + 480 * args.zones + (240 + args.reopen_delay) * args.reopen)
        if not timeline:
            output.write(b"\n")
            diagnostics.seek(0)
            shutil.copyfileobj(diagnostics, output)
    text = log.read_text(errors="replace")
    data = parse(text)
    if args.test_relief and result.returncode == 0 and len(data["relief"]) != 1:
        raise ValueError(f"missing allocator experiment: {log}")
    if args.upgrade:
        for kind, key in [("shaders", "BABOON_TEST_SHADER_DIR"), ("recipes", "BABOON_TEST_PIPELINE_DIR")]:
            data[kind + "_files"] = {p.name: p.stat().st_size for p in Path(env[key]).glob("*") if p.is_file()}
    if args.thread_cpu and data["frames"] and len(re.findall(r"(?m)^(?:test .*? \.\.\. )?caller ", text)) != data["frames"]:
        raise ValueError(f"incomplete thread CPU samples: {log}")
    if args.reopen_delay and result.returncode == 0:
        phases = [r["phase"] for r in data["residency"] if r["phase"] in {"before_reopen", "reopened"}]
        if phases != ["before_reopen", "reopened"] * args.reopen:
            raise ValueError(f"delayed reopen markers missing; rebuild the instrumented binary: {log}")
    if args.natural_idle and any(r["phase"] == "trimmed" for r in data["residency"]):
        raise ValueError("binary forced source-table trim; natural idle requires an instrumented build")
    if args.load_threads and (not data["load_workers"] or any(job["threads"] != args.load_threads for job in data["load_workers"])):
        raise ValueError(f"requested loader width not observed: {log}")
    data.update(name=name, seconds=round(time.monotonic() - start, 3), status=result.returncode)
    data["ok"] = (result.returncode == 0 and "1 passed" in text and
                  (data["frames"] > 0 or route in {"bridge", "sanctuary", "m10_walk"}) and
                  (route in {"bridge", "sanctuary", "m10_walk"} or
                   "size=[" + args.size.replace("x", ", ") + "]" in text) and
                  (not args.trace or any(r["phase"] == "closed" for r in data["residency"])))
    (folder / (name + ".json")).write_text(json.dumps(data, indent=2))
    print({k: v for k, v in data.items() if not isinstance(v, list)}, flush=True)
    if not data["ok"]:
        failure = text.partition("panicked at ")[2]
        print(failure[:600] if failure else text[-600:], flush=True)
    return data["ok"]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("binary", type=Path)
    parser.add_argument("--control", type=Path, help="second binary, alternating order for paired trials")
    parser.add_argument("--kits", type=Path, default=Path.home() / "Halo")
    parser.add_argument("--routes", nargs="+", default=ROUTES)
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--same-path", action="store_true",
                        help="run paired executables under one temporary pathname, alternating control first")
    parser.add_argument("--trace", action="store_true", help="enable allocator and phase accounting")
    parser.add_argument("--memory-detail", action="store_true", help="include macOS malloc zone statistics and Metal allocation at phase marks")
    parser.add_argument("--test-relief", action="store_true", help="ask macOS malloc for pressure relief once after the final idle sample")
    parser.add_argument("--completed", action="store_true", help="serialize submissions and wait on the current frame")
    parser.add_argument("--stages", action="store_true", help="request per-stage timestamps")
    parser.add_argument("--sustain", action="store_true", help="run 24 turns per timed camera")
    parser.add_argument("--thread-cpu", action="store_true", help="sample calling thread CPU time during timed turns")
    parser.add_argument("--buffered-control", action="store_true", help="use this binary with buffered frame indices as the control")
    parser.add_argument("--serial-prepare", action="store_true", help="same binary; run live preparation inline on candidate")
    parser.add_argument("--cache-control", choices=["shaders", "recipes"], help="fresh control directory each trial; candidate reuses its own after trial 0")
    parser.add_argument("--upgrade", action="store_true", help="seed isolated per-route caches with --control, then alternate builds sharing them")
    parser.add_argument("--idle", type=int, default=0)
    parser.add_argument("--natural-idle", action="store_true", help="leave source tables to production idle retirement")
    parser.add_argument("--load-threads", type=int, help="test-support preview load pool width including caller")
    parser.add_argument("--zones", type=int, default=0, help="extra Kiva to zone 0 and back cycles")
    parser.add_argument("--reopen", type=int, default=0, help="open, render and close again in the same process")
    parser.add_argument("--reopen-delay", type=int, default=0, help="seconds of idle app frames before each reopen")
    parser.add_argument("--size", choices=["2460x1568", "1280x720"], default="2460x1568")
    parser.add_argument("--budget", type=int, help="fixed renderer cache budget in MiB")
    parser.add_argument("--max-range-mib", type=int, default=4096, help="pressure trial safety cutoff for cumulative logical range reads")
    args = parser.parse_args()
    if args.memory_detail and (not args.trace or sys.platform != "darwin"):
        parser.error("--memory-detail requires --trace on macOS")
    if args.test_relief and (not args.memory_detail or not args.natural_idle):
        parser.error("--test-relief requires --memory-detail --natural-idle")
    if args.upgrade and not (args.trace and args.same_path and args.control and args.repeat >= 2):
        parser.error("--upgrade requires --trace --same-path --control <prior binary> --repeat 2 or more")
    if args.serial_prepare:
        if args.control or args.buffered_control or args.cache_control:
            parser.error("--serial-prepare requires no other control")
        args.control = args.binary
    if args.cache_control:
        if args.control or args.buffered_control or args.repeat < 2 or not args.trace:
            parser.error("--cache-control requires --trace, --repeat >=2 and no other control")
        args.control = args.binary
    if args.buffered_control:
        if args.control:
            parser.error("--buffered-control already selects the control binary")
        args.control = args.binary
    if args.same_path and not args.control:
        parser.error("--same-path requires --control")
    if args.reopen_delay < 0 or (args.reopen_delay and not args.reopen):
        parser.error("--reopen-delay requires --reopen and a nonnegative delay")
    if args.repeat < 1 or min(args.zones, args.idle, args.reopen) < 0 or (args.budget is not None and args.budget < 0) or args.max_range_mib <= 0:
        parser.error("repeat must be positive; idle and budget must be nonnegative")
    if any(not re.fullmatch("[a-z0-9_]+", r) for r in args.routes):
        parser.error("invalid route")
    if (args.idle or args.reopen) and not args.trace:
        parser.error("--idle and --reopen require --trace")
    if args.natural_idle and (not args.trace or args.idle < 1):
        parser.error("--natural-idle requires --trace and positive --idle")
    if args.load_threads is not None and (not args.trace or args.load_threads < 1):
        parser.error("--load-threads requires --trace and a positive count")
    temp = Path(tempfile.gettempdir()) / "opencode"
    folder = Path(tempfile.mkdtemp(prefix="baboon-efficiency-", dir=temp if temp.is_dir() else None))
    print(folder, flush=True)
    builds = [("candidate", args.binary.resolve())]
    if args.control:
        builds.append(("control", args.control.resolve()))
    manifest = dict(platform=platform.platform(), machine=platform.machine(),
                    backend=os.getenv("WGPU_BACKEND", "auto"), distinct_targets="BLAM_DISTINCT_TARGETS" in os.environ,
                    bound_only="BLAM_WARM_BOUND_ONLY" in os.environ, camera_images="BLAM_CAMERA_IMAGES" in os.environ,
                    near_mib=os.getenv("BLAM_NEAR_MIB"),
                    intervals="BABOON_READ_INTERVALS" in os.environ,
                    spans=os.getenv("BLAM_PROFILE_IMPOSTER_SPANS") == "1",
                    waiting_images=os.getenv("BLAM_TRACE_WAITING_IMAGES") == "1",
                    frame_residency=os.getenv("BLAM_FRAME_RESIDENCY") == "1",
                    vertex_pages=os.getenv("BLAM_PROFILE_VERTEX_PAGES") == "1",
                    vertex_groups=os.getenv("BLAM_DISTINCT_VERTEX_GROUPS") != "0",
                    expanded_probes="BLAM_EXPANDED_PROBES" in os.environ,
                    size=args.size, trace=args.trace, same_path=args.same_path,
                    memory_detail=args.memory_detail,
                    test_relief=args.test_relief,
                    completed=args.completed, stages=args.stages, sustain=args.sustain, thread_cpu=args.thread_cpu,
                    buffered_control=args.buffered_control,
                    serial_prepare=args.serial_prepare,
                    cache_control=args.cache_control,
                    upgrade=args.upgrade, verify_imposter_indices="BLAM_VERIFY_IMPOSTER_INDICES" in os.environ,
                    repeat=args.repeat, idle=args.idle, natural_idle=args.natural_idle, load_threads=args.load_threads,
                    zones=args.zones, reopen=args.reopen, reopen_delay=args.reopen_delay, routes=args.routes,
                    budget_mib=args.budget, max_range_mib=args.max_range_mib,
                    sha256={role: identity(exe) for role, exe in builds})
    (folder / "manifest.json").write_text(json.dumps(manifest, indent=2))
    passed = True
    if args.same_path:
        builds.reverse()
    try:
        for i in range(args.repeat):
            for route in args.routes:
                for role, exe in builds[::1 if i % 2 == 0 else -1]:
                    if args.same_path:
                        # New inode for each launch; never overwrite an executable in place.
                        shutil.copy2(exe, folder / "next")
                        exe = folder / "editor-test"
                        os.replace(folder / "next", exe)
                    passed &= trial(args, folder, exe, role, route, i)
    finally:
        if args.same_path:
            for name in ("next", "editor-test"):
                (folder / name).unlink(missing_ok=True)
    return 0 if passed else 1


if __name__ == "__main__":
    sys.exit(main())
