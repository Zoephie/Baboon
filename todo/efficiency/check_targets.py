"""Compare all seven opening views with and without scratch texture reuse.

Use a blam-render library test executable built with feature test-support.
The comparison always writes to a new temporary directory.
"""
from pathlib import Path
import os
import subprocess
import sys
import tempfile

from measure import KITS, ROOT


def main():
    binary = Path(sys.argv[1]).resolve(strict=True)
    reference = Path(sys.argv[2]).resolve(strict=True) if len(sys.argv) > 2 else binary
    temp = Path(tempfile.gettempdir()) / "opencode"
    folder = Path(tempfile.mkdtemp(prefix="scratch-compare-", dir=temp if temp.is_dir() else None))
    print(folder, flush=True)
    env = os.environ.copy()
    for key in ["BLAM_SKIP_GPU_TESTS", "BLAM_RENDER_BLESS", "BLAM_DISTINCT_TARGETS"]:
        env.pop(key, None)
    for key, kit in KITS.items():
        env.setdefault("BLAM_TEST_" + key, str(Path.home() / "Halo" / (kit + "_mcc")))
    env["BLAM_TEST_REQUIRE_KITS"] = ",".join(kit + "_mcc" for kit in KITS.values())
    env["BLAM_RENDER_GOLDENS_DIR"] = str(folder / "distinct")
    failed = []
    for game in ["halo_ce", "halo_2", "halo_3", "odst", "reach", "halo_4", "h2a"]:
        test = "render::render::level_tests::" + game + "_level_golden"
        for mode in ["distinct", "shared"]:
            log = folder / f"{game}-{mode}.log"
            run = env.copy()
            if mode == "distinct":
                run.update(BLAM_DISTINCT_TARGETS="1", BLAM_RENDER_BLESS="1")
            with log.open("w") as stream:
                exe = reference if mode == "distinct" else binary
                status = subprocess.run([exe, "--exact", test, "--nocapture", "--test-threads=1"],
                                        cwd=ROOT.parent / "blam-tags/blam-render", env=run,
                                        stdout=stream, stderr=subprocess.STDOUT, timeout=300)
            text = log.read_text(errors="replace")
            ok = status.returncode == 0 and "1 passed;" in text and "skipped, no" not in text
            print(game, mode, "passed" if ok else text[-900:], flush=True)
            if not ok:
                failed.append(game)
                break
    return int(bool(failed))


if __name__ == "__main__":
    sys.exit(main())
