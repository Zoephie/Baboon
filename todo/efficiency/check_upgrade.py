"""Verify same-translator pack reuse and build-specific recipe isolation after --upgrade."""
import json
from pathlib import Path
import sys


def check(folder):
    manifest = json.loads((folder / "manifest.json").read_text())
    if not manifest.get("upgrade") or len(set(manifest["sha256"].values())) != 2:
        raise ValueError("expected an --upgrade run with distinct binaries")
    for route in manifest["routes"]:
        files = set()
        packs = set()
        for index in range(manifest["repeat"]):
            for role in (["control", "candidate"] if index % 2 == 0 else ["candidate", "control"]):
                path = folder / f"{route}-{index}-{role}.json"
                trial = json.loads(path.read_text())
                if not trial["ok"] or trial["holds"]:
                    raise ValueError(f"failed or held: {path}")
                mark = next(m for m in trial["residency"] if m["phase"] == "settled")
                recipes = {k for k, size in trial["recipes_files"].items() if k.endswith(".json") and size}
                current = {k for k, size in trial["shaders_files"].items() if k.endswith(".pack") and size}
                first = index == 0 and role == "control"
                if first:
                    packs = current
                    if not packs or mark["shader_from_disk"] or not mark["shader_translated"]:
                        raise ValueError(f"missing cold seed: {path}")
                elif not packs.intersection(current) or not mark["shader_from_disk"] or mark["shader_translated"]:
                    raise ValueError(f"translation reuse failed: {path}")
                if len(recipes) != (1 if first else 2) or not files.issubset(recipes):
                    raise ValueError(f"unexpected recipe files: {path}")
                files = recipes
                if bool(mark["compiler_tables"][1]) != (index > 0):
                    raise ValueError(f"unexpected replay activity: {path}")
        print(route, "shared translations, isolated recipes, replay on reopen")


if __name__ == "__main__":
    check(Path(sys.argv[1]))
