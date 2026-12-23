"""Summarize shader retention, staging and simulation samples from measure.py."""
import argparse
import json
from pathlib import Path
from statistics import mean, median

PHASES = ("objects", "effects", "game_step", "visibility", "view", "stages")


def mib(value):
    return round(value / 2**20, 3)


def summarize(path):
    row = json.loads(path.read_text())
    if not row["ok"] or row["holds"]:
        raise ValueError(f"incomplete or held pictures: {path}")
    marks = row["residency"]
    if not marks:
        raise ValueError(f"expected --trace: {path}")
    drained = next(r for r in marks if r["phase"] == "drained")
    idle = next((r for r in reversed(marks) if r["phase"] == "idle"), marks[-1])
    first = next(r for r in marks if r["phase"] == "settled")
    samples = row.get("world_cpu", [])
    expected = row["frames"] or len(row["frame_storage"])
    if samples and expected and len(samples) != expected:
        raise ValueError(f"expected {expected} world samples, saw {len(samples)}: {path}")
    phases = {}
    if samples:
        for name, phase in zip(PHASES, zip(*samples)):
            ns, allocations, calls = zip(*phase)
            phases[name] = dict(calls=sum(calls), us=round(mean(ns) / 1000, 2),
                                allocs=round(mean(allocations), 2))
    stages = {}
    if row["frames"]:
        lines = [line.split() for line in path.with_suffix(".log").read_text().splitlines()
                 if line.startswith(("phase ", "test app::tests::shots::scenario_rotation::scenario_rotation_frame_cost ... phase "))]
        if len(lines) != row["frames"]:
            raise ValueError(f"missing phase records: {path}")
        for key, column in [("plan", -14), ("prepare", -13), ("record", -12), ("draws", -11)]:
            stages[key] = median(int(line[column]) for line in lines)
    data = dict(run=row["name"], frames=expected, simulation=phases, median_render=stages,
                shader_MiB=[mib(r["shader_bytes"]) for r in (drained, idle)],
                modules=[r["modules"] for r in (drained, idle)],
                pipelines=[r["pipelines"] for r in (drained, idle)],
                layouts=[r.get("compiler_tables") for r in (drained, idle)],
                idle_phase=idle["phase"], peak_targets_MiB=mib(max(r["targets"] for r in marks)),
                spare_MiB=mib(drained.get("spare_picture_bytes", 0)),
                underruns=max(r["audio_underruns"] for r in marks))
    if samples and len(samples[0]) > 6:
        misses = [sample[6] for sample in samples if sample[6][2]]
        data["imposter_misses"] = dict(
            frames=len(misses), calls=sum(m[2] for m in misses),
            median_us=round(median(m[0] for m in misses) / 1000, 2) if misses else 0,
            allocations=sum(m[1] for m in misses))
    if "compiler_work" in drained:
        data["compiler_work"] = drained["compiler_work"]
        data["after_settle"] = [end - start for end, start in zip(drained["compiler_work"], first["compiler_work"])]
    if "shader_work" in drained:
        data["shader_work"] = drained["shader_work"]
        data["reopens"] = [
            dict(idle_MiB=mib(before["shader_bytes"]),
                 shader_delta=[b - a for a, b in zip(before["shader_work"][2], after["shader_work"][2])],
                 compiler_delta=[b - a for a, b in zip(before["compiler_work"], after["compiler_work"])])
            for before, after in zip(marks, marks[1:])
            if before["phase"] == "before_reopen" and after["phase"] == "reopened"
        ]
    if row["frame_storage"]:
        data["peak_staging_spare_MiB"] = mib(max(r["lanes"][5][1] for r in row["frame_storage"]))
    if row["uploads"]:
        data["index_bytes"] = sum(u["frame_indices"] for u in row["uploads"])
    return data


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("folder", type=Path)
    folder = parser.parse_args().folder
    manifest = json.loads((folder / "manifest.json").read_text())
    for route in manifest["routes"]:
        for i in range(manifest["repeat"]):
            for role in manifest["sha256"]:
                print(json.dumps(summarize(folder / f"{route}-{i}-{role}.json")))
