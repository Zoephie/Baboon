"""Attribute frame tails in paired rotation logs without summing overlapping timings."""
import argparse
import json
from pathlib import Path
from statistics import median


def records(path, cpu):
    row = json.loads(path.read_text())
    if not row["ok"] or row["holds"] or not row["frames"]:
        raise ValueError(f"missing timed turn: {path}")
    phases, callers = {}, {}
    for line in path.with_suffix(".log").read_text(errors="replace").splitlines():
        if line.startswith("test "):
            line = line.partition(" ... ")[2]
        kind, _, data = line.partition(" ")
        if kind not in ("phase", "caller"):
            continue
        target, columns = (phases, 14) if kind == "phase" else (callers, 6)
        frame, *values = data.rsplit(maxsplit=columns)
        if frame in target or len(values) != columns:
            raise ValueError(f"invalid {kind} for {frame} in {path}")
        target[frame] = list(map(float, values))
    if len(phases) != row["frames"] or (cpu and phases.keys() != callers.keys()):
        raise ValueError(f"unmatched frame records: {path}")
    for frame, values in phases.items():
        plan, prep, record, draws, _, uploaded, _, _, ui, encode, finish, submit, wait, total = values
        timing = dict(total=total, wait=wait, before_wait=total - wait, ui=ui, encode=encode,
                      finish=finish, submit=submit, plan=plan / 1000, prepare=prep / 1000,
                      record=record / 1000, draws=draws, uploaded=uploaded)
        if cpu:
            ui_ns, encode_ns, rest_ns, setup_us, bind_us, flush_us = callers[frame]
            timing.update(ui_cpu=ui_ns / 1e6, encode_cpu=encode_ns / 1e6, rest_cpu=rest_ns / 1e6,
                          setup=setup_us / 1000, bind=bind_us / 1000, flush=flush_us / 1000)
        yield frame, timing


def summarize(folder, threshold):
    manifest = json.loads((folder / "manifest.json").read_text())
    for route in manifest["routes"]:
        if route in ("bridge", "sanctuary", "m10_walk"):
            continue
        for role in manifest["sha256"]:
            runs, tails = [], []
            for i in range(manifest["repeat"]):
                path = folder / f"{route}-{i}-{role}.json"
                frames = dict(records(path, manifest.get("thread_cpu")))
                runs.append({k: median(f[k] for f in frames.values()) for k in next(iter(frames.values()))})
                tails.extend(dict(run=i, frame=name, **t) for name, t in frames.items() if t["total"] > threshold)
            print(json.dumps(dict(route=route, role=role, completed=manifest.get("completed", False),
                                  medians={k: round(median(r[k] for r in runs), 4) for k in runs[0]},
                                  tails=tails)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    parser.add_argument("--threshold", type=float, default=33)
    args = parser.parse_args()
    summarize(args.folder, args.threshold)
