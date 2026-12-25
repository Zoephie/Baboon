"""Bound concurrent scratch IDA processes; one owner per source database."""
import fcntl
import os
from pathlib import Path
import subprocess
import sys


if __name__ == "__main__":
    # Owner assignments in the inventory give large DBs different lanes.
    lane = int(sys.argv[1])
    if lane not in (0, 1, 2):
        raise SystemExit("lane must be 0, 1 or 2")
    with (Path(os.environ["TMPDIR"]) / "opencode" / f"baboon-ida-{lane}.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        sys.exit(subprocess.call(sys.argv[2:], pass_fds=(lock.fileno(),)))
