"""Capture live macOS allocation stacks between closed preview generations."""
import argparse
from collections import defaultdict
import json
import os
from pathlib import Path
import re
import subprocess
import sys
import tempfile

from measure import KITS, ROOT, TEST, identity


def capture(exe, route, cycles):
    folder = Path(tempfile.mkdtemp(prefix="idle-stacks-", dir=Path(tempfile.gettempdir()) / "opencode"))
    print(folder, flush=True)
    env = os.environ.copy()
    for name, kit in KITS.items():
        env.setdefault("BLAM_TEST_" + name, str(Path.home() / "Halo" / (kit + "_mcc") / "tags"))
    env.update(BABOON_ROTATION=route, BABOON_ROTATION_PROFILE="1", BABOON_RESIDENCY="1",
               BABOON_MEMORY_DETAIL="1", BABOON_REOPEN=str(cycles), BABOON_REOPEN_DELAY="13",
               BABOON_NATURAL_IDLE="1", BABOON_STACK_BARRIER="1", MallocStackLogging="lite",
               BABOON_TEST_PIPELINE_DIR=str(folder / "pipelines"))
    (folder / "manifest.json").write_text(json.dumps(dict(sha256=identity(exe), route=route, cycles=cycles)))
    marks = []
    with (folder / "stdout.log").open("w") as log, (folder / "stderr.log").open("w") as errors:
        with subprocess.Popen([exe, "--exact", TEST, "--ignored", "--test-threads=1", "--nocapture"],
                              cwd=ROOT, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE,
                              stderr=errors, text=True) as child:
            try:
                for line in child.stdout:
                    log.write(line)
                    if not line.startswith("residency "):
                        continue
                    row = json.loads(line[len("residency "):])
                    if row["phase"] != "before_reopen":
                        continue
                    marks.append(row)
                    n = len(marks)
                    if any(row[k] for k in ("live_assets", "live_levels", "views", "pipeline_pending", "modules")):
                        raise ValueError("renderer still active at snapshot")
                    if n in (1, 2, cycles):
                        with (folder / f"bycount{n}").open("w") as out:
                            subprocess.run(["malloc_history", str(child.pid), "-allByCount", "-quiet"],
                                           stdout=out, stderr=errors, check=True, timeout=180)
                    child.stdin.write("next\n")
                    child.stdin.flush()
            finally:
                child.stdin.close()
            if child.wait() or len(marks) != cycles:
                raise ValueError(f"missing idle marks or failed trial: {folder}")
    return folder


def compare(files, depth):
    # Compare counts within one process. Repeated stacks can differ in
    # their outer job dispatch, so also group by the innermost frames.
    groups = defaultdict(lambda: [[0, 0] for _ in files])
    for i, path in enumerate(files):
        with path.open(errors="replace") as stream:
            for line in stream:
                match = re.match(r"(\d+) calls? for (\d+) bytes: (.*)", line)
                if match:
                    key = " | ".join(frame.split(") ", 1)[-1].strip()
                                     for frame in match[3].split(" | ")[-depth:])
                    groups[key][i][0] += int(match[1])
                    groups[key][i][1] += int(match[2])
    if not groups or any(not any(g[i][0] for g in groups.values()) for i in range(len(files))):
        raise ValueError("no stack records; check malloc_history output")
    for key, values in groups.items():
        print(json.dumps(dict(stack=key, calls=[x[0] for x in values], bytes=[x[1] for x in values],
                              delta_calls=values[-1][0] - values[0][0], delta_bytes=values[-1][1] - values[0][1])))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--binary", type=Path)
    source.add_argument("--compare", nargs="+", type=Path)
    parser.add_argument("--route", default="kiva")
    parser.add_argument("--cycles", type=int, default=5)
    parser.add_argument("--depth", type=int, default=4)
    args = parser.parse_args()
    if args.cycles < 3 or args.depth < 1:
        parser.error("use at least three cycles and a positive depth")
    if args.binary:
        if sys.platform != "darwin":
            parser.error("capture requires macOS")
        capture(args.binary.resolve(strict=True), args.route, args.cycles)
    elif len(args.compare) < 2:
        parser.error("provide at least two snapshots")
    else:
        compare(args.compare, args.depth)
