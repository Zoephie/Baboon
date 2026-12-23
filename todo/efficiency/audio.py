"""Run prebuilt device-free audio checks. Store only measurements and logs in scratch."""
import argparse
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from measure import KITS, ROOT, identity


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("app", type=Path)
    parser.add_argument("engine", type=Path)
    parser.add_argument("--kits", type=Path, default=Path.home() / "Halo")
    parser.add_argument("--repeat", type=int, default=1)
    args = parser.parse_args()
    if args.repeat < 1:
        parser.error("repeat must be positive")
    app, engine = (exe.resolve(strict=True) for exe in (args.app, args.engine))
    kits = args.kits.resolve()
    env = os.environ.copy()
    for key, kit in KITS.items():
        env["BLAM_TEST_" + key] = str(kits / (kit + "_mcc") / "tags")
    scratch = Path(tempfile.gettempdir()) / "opencode"
    out = Path(tempfile.mkdtemp(prefix="audio-lifecycle-", dir=scratch if scratch.is_dir() else None))
    print(out, flush=True)
    rows = []
    cases = [(kit + "_mcc", app, "benchmark_real_kit_audio_lifecycle") for kit in KITS.values()]
    cases += [("queue", engine, "benchmark_cancelled_music_queue"), ("transport", engine, "bench_primed_render_transport")]
    for i in range(args.repeat):
        for name, binary, test in cases:
            run = subprocess.run([binary, "--ignored", "--test-threads=1", "--nocapture", test],
                                 cwd=ROOT if binary == app else ROOT.parent / "blam-tags/blam-audio",
                                 env=dict(env, BABOON_AUDIO_LIFECYCLE=name), timeout=240,
                                 stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
            log = out / f"{name}-{i}.log"
            log.write_text(run.stdout)
            ok = run.returncode == 0 and "test result: ok. 1 passed;" in run.stdout
            row = {"name": name, "repeat": i, "ok": ok}
            if binary == app:
                row.update({k: int(v) for k, v in re.findall(r"\b(\w+)=(\d+)(?=[;\s])", run.stdout)})
                row["ok"] = ok and row.get("decodes") == 2 and row.get("cached_bytes") == 0
            rows.append(row)
            print(row if row["ok"] else run.stdout[-900:], flush=True)
    report = {"app": identity(app), "engine": identity(engine), "runs": rows}
    (out / "report.json").write_text(json.dumps(report, indent=2))
    return int(not all(r["ok"] for r in rows))


if __name__ == "__main__":
    sys.exit(main())
