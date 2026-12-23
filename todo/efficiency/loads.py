"""Summarize measure.py source, loader and retirement traces without kit paths."""
import argparse
import json
from pathlib import Path
import re


def mib(size):
    return round(size / (1 << 20), 2)


def summarize(path):
    run = json.loads(path.read_text())
    if not run["ok"] or not run["residency"]:
        raise ValueError(f"failed or untraced: {path}")
    phases = run["residency"]
    closed = [r for r in phases if r["phase"] == "closed"]
    end = phases[-1]
    if not closed or end["phase"] != "idle":
        raise ValueError(f"missing closure or idle observation: {path}")
    jobs = [dict((k, int(v)) for k, v in re.findall(r"(\w+): (\d+)", j)) for j in run["jobs"]]
    def read_bytes(row):
        return sum(row[k] for k in ("whole_bytes", "skim_bytes", "range_bytes"))
    def retained(row):
        return [mib(row[k]) for k in ("raw_bytes", "form_bytes", "gpu_estimate")]
    def intervals(rows):
        return [mib(sum(k["totals"][s] for k in rows)) for s in ("bytes", "repeated_bytes", "exact_duplicate_bytes")]
    return {
        "trial": run["name"],
        "through_close_MiB": mib(read_bytes(closed[0])),
        "after_close_MiB": mib(read_bytes(end) - read_bytes(closed[0])),
        "intervals_total_repeat_exact_MiB": intervals(run.get("read_kinds", [])) if "read_kinds" in run else None,
        "phase_intervals_MiB": [[p["phase"], *intervals(p["by_kind"])] for p in run.get("read_phase", [])],
        "layouts_hits_parses_races": [end.get(k) for k in ("layout_hits", "layout_parses", "layout_wait_hits")],
        "inline_lookups": sum(j.get("single_state_reads", 0) for j in jobs),
        "lighting_reuse_MiB": mib(sum(j.get("reach_bsp_lighting_bytes_avoided", 0) for j in jobs)),
        "workers": run.get("load_workers", []),
        "hints": run.get("load_hints", []),
        "raw_form_gpu_closed_MiB": retained(closed[-1]),
        "raw_form_gpu_idle_MiB": retained(end),
        "forced_trim": any(r["phase"] == "trimmed" for r in phases),
        "rust_peak_MiB": mib(end["rust_peak"]),
        "peak_levels": max(r["live_levels"] for r in phases),
        "remaining_levels_assets": [end["live_levels"], end["live_assets"]],
        "holds": run["holds"],
        "underruns": max(r["audio_underruns"] for r in phases),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    folder = parser.parse_args().folder
    manifest = json.loads((folder / "manifest.json").read_text())
    for route in manifest["routes"]:
        for i in range(manifest["repeat"]):
            for role in manifest["sha256"]:
                print(json.dumps(summarize(folder / f"{route}-{i}-{role}.json")))


if __name__ == "__main__":
    main()
