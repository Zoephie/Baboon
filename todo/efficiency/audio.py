"""Run prebuilt device-free audio checks. Store only measurements and logs in scratch."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import platform

from measure import KITS, ROOT, identity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("engine", type=Path)
    parser.add_argument("--kits", type=Path, default=Path.home() / "Halo")
    parser.add_argument("--repeat", type=int, default=1)
    parser.add_argument("--control", type=Path, help="previous app test binary with the PCM reference probe")
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("repeat must be positive")
    app, engine = (exe.resolve(strict=True) for exe in (args.app, args.engine))
    kits = args.kits.resolve()
    env = os.environ.copy()
    env.pop("BABOON_AUDIO_REFERENCE", None)
    env.pop("BABOON_AUDIO_RECORD_REFERENCE", None)
    for key, kit in KITS.items():
        env["BLAM_TEST_" + key] = str(kits / (kit + "_mcc") / "tags")
    scratch = Path(tempfile.gettempdir()) / "opencode"
    out = Path(tempfile.mkdtemp(prefix="audio-lifecycle-", dir=scratch if scratch.is_dir() else None))
    print(out, flush=True)
    rows = []
    cases = [(kit + "_mcc", app, "benchmark_real_kit_audio_lifecycle") for kit in KITS.values()]
    control = args.control.resolve(strict=True) if args.control else None
    if control:
        cases = [(name, exe, test) for name, _, test in cases for exe in (control, app)]
    cases += [("queue", engine, "benchmark_cancelled_music_queue"), ("transport", engine, "bench_primed_render_transport")]
    for i in range(args.repeat):
        for name, binary, test in cases:
            trial = dict(env, BABOON_AUDIO_LIFECYCLE=name)
            if control and binary != engine:
                trial["BABOON_AUDIO_REFERENCE"] = str(out)
                if binary == control:
                    trial["BABOON_AUDIO_RECORD_REFERENCE"] = "1"
            prefix = ["/usr/bin/time", "-l"] if platform.system() == "Darwin" else []
            try:
                run = subprocess.run([*prefix, binary, "--ignored", "--test-threads=1", "--nocapture", test],
                                     cwd=ROOT if binary != engine else ROOT.parent / "blam-tags/blam-audio",
                                     env=trial, timeout=240,
                                     stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            finally:
                if control and binary == app:
                    (out / name).unlink(missing_ok=True)
            label = "control-" + name if binary == control else name
            log = out / f"{label}-{i}.log"
            log.write_text(run.stdout)
            ok = run.returncode == 0 and "test result: ok. 1 passed;" in run.stdout
            row = {"name": label, "repeat": i, "ok": ok}
            if binary != engine:
                row.update({k: int(v) for k, v in re.findall(r"\b(\w+)=(\d+)(?=[;\s])", run.stdout)})
                for metric in ("maximum resident set size", "peak memory footprint"):
                    if match := re.search(r"(\d+)\s+" + metric, run.stdout):
                        row[metric] = int(match[1])
                row["ok"] = ok and row.get("decodes") == 2 and row.get("cached_bytes") == 0
                if control and binary == app:
                    row["ok"] &= (row.get("matched_samples", 0) > 0
                                  and row.get("matched_samples", 0) * 2 == row.get("backing_bytes")
                                  and row.get("paced_misses") == 0)
            rows.append(row)
            print(row if row["ok"] else run.stdout[-900:], flush=True)
    report = {"app": identity(app), "engine": identity(engine), "runs": rows}
    if control:
        report["control"] = identity(control)
    (out / "report.json").write_text(json.dumps(report, indent=2))
    return int(not all(r["ok"] for r in rows))


if __name__ == "__main__":
    sys.exit(main())
