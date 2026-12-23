"""Check render owner retirement after repeated closes; report memory drift separately."""
import json
from pathlib import Path
import sys


RETIRED = ("live_levels", "live_assets", "views", "mesh_queue", "texture_pending",
           "pipeline_pending", "pipelines", "modules", "gpu_estimate")


def check(folder):
    manifest = json.loads((folder / "manifest.json").read_text())
    if not manifest["natural_idle"] or manifest["idle"] <= 10 or manifest["reopen"] < 10:
        raise ValueError("requires >=10 reopens and natural idle longer than the 10 s grace")
    for route in manifest["routes"]:
        for i in range(manifest["repeat"]):
            for role in manifest["sha256"]:
                path = folder / f"{route}-{i}-{role}.json"
                trial = json.loads(path.read_text())
                if not trial["ok"] or trial["holds"]:
                    raise ValueError(f"incomplete or held view: {path}")
                marks = trial["residency"]
                def phase(name):
                    return [m for m in marks if m["phase"] == name]
                cycles = manifest["reopen"]
                if len(phase("closed")) != cycles + 1 or len(phase("reopened")) != cycles or len(phase("idle")) != 1:
                    raise ValueError(f"missing close or reopen: {path}")
                if route == "kiva" and any(len(phase(name)) != manifest["zones"] + 1 for name in ("zone0", "zone5")):
                    raise ValueError(f"missing zone transition: {path}")
                idle = phase("idle")
                if manifest.get("reopen_delay", 0) > 10:
                    if len(phase("before_reopen")) != cycles:
                        raise ValueError(f"missing delayed reopen: {path}")
                    idle = phase("before_reopen") + idle
                for n, mark in enumerate(idle):
                    held = {k: mark[k] for k in RETIRED if mark[k]}
                    if held:
                        raise ValueError(f"surviving render owners or resources at idle {n}: {held}, {path}")
                metrics = {k: [round(m[k] / 2**20, 2) for m in idle]
                           for k in ("rust_net", "footprint", "malloc_live", "malloc_reserved", "metal_allocated")
                           if all(m.get(k) is not None for m in idle)}
                print(json.dumps(dict(name=trial["name"], cycles=cycles, idle_MiB=metrics,
                                      underruns=max(m["audio_underruns"] for m in marks))))


if __name__ == "__main__":
    for arg in sys.argv[1:]:
        check(Path(arg))
