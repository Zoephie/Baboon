"""Summarize paired measure.py trials. Reject missing pairs and retain outliers."""
import json
from pathlib import Path
from statistics import median
import sys


def summary(values):
    return f"{median(values):.2f} ({min(values):.2f}–{max(values):.2f})"


def summarize(folder):
    manifest = json.loads((folder / "manifest.json").read_text())
    pairs = manifest["repeat"]
    print(f'{pairs} pairs per route, {manifest["size"]}, trace={manifest["trace"]}')
    print("| Route | Control peak MiB | Candidate peak MiB | Paired Δ MiB | Median frame ms C → N | p95 ms C → N | >33 ms C → N |")
    print("|---|---:|---:|---:|---:|---:|---:|")
    for route in manifest["routes"]:
        crossing = route in {"bridge", "sanctuary", "m10_walk"}
        def trial(index, role):
            file = folder / f"{route}-{index}-{role}.json"
            result = json.loads(file.read_text())
            if not result["ok"] or result["holds"] or (not crossing and not result["frames"]):
                raise ValueError(f"failed or incomplete trial: {file}")
            return result
        runs = [(trial(i, "control"), trial(i, "candidate")) for i in range(pairs)]
        if any(a["frames"] != b["frames"] or a["adapter"] != b["adapter"] for a, b in runs):
            raise ValueError(f"mismatched samples: {route}")
        def times(key, combine=median):
            if crossing:
                return "n/a"
            return " → ".join(f"{combine(pair[role][key] for pair in runs):.2f}" for role in (0, 1))
        if "peak memory footprint" in runs[0][0]:
            old, new = [[pair[role]["peak memory footprint"] / 2**20 for pair in runs] for role in (0, 1)]
            memory = f"{summary(old)} | {summary(new)} | {summary([b - a for a, b in zip(old, new)])}"
        else:
            memory = "n/a | n/a | n/a"
        print(f"| {route} | {memory} | {times('median')} | {times('p95')} | {times('over33', sum)} |")


if __name__ == "__main__":
    summarize(Path(sys.argv[1]))
