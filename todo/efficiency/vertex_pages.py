"""Replay whole-mesh page splits on large vertex backings from an instrumented run."""
import argparse
import json
from pathlib import Path


def partition(size, runs, cap):
    # Only claim an exact split if every byte is explained by one mesh.
    pages = []
    start = end = 0
    for lo, hi in runs:
        if lo != end or not lo < hi <= size:
            return None
        if end > start and hi - start > cap:
            pages.append((start, end))
            start = end
        end = hi
    if size != end:
        return None
    return pages + [(start, end)]


def demand(pages, spans):
    return sum(hi - lo for lo, hi in pages if any(a < hi and b > lo for a, b in spans))


def report(path):
    sources, reads, steps = {}, {}, {}
    with path.open(errors="replace") as log:
        for line in log:
            if line.startswith("mesh_page "):
                row = json.loads(line.partition(" ")[2])
                sources[row["id"]] = row
            elif line.startswith("mesh_spans "):
                row = json.loads(line.partition(" ")[2])
                reads.setdefault(row["id"], {})[row["frame"]] = row["ranges"]
            elif line.startswith("frame_storage "):
                row = json.loads(line.partition(" ")[2])
                steps[row["frame"]] = (row["pass"], row["step"])
    if not sources or not steps:
        raise ValueError("need BLAM_FRAME_RESIDENCY=1 and BLAM_PROFILE_VERTEX_PAGES=1 with --trace")
    for key, source in sources.items():
        frames = reads.get(key, {})
        if not frames:
            continue
        size = source["bytes"]
        for cap in (1, 4, 8):
            pages = partition(size, source["ranges"], cap << 20)
            if pages is None:
                yield dict(source_bytes=size, status="incomplete or overlapping runs")
                break
            if len(pages) < 2:
                continue
            samples = [demand(pages, spans) for frame, spans in frames.items() if frame in steps]
            if samples:
                yield dict(source_bytes=size, cap_mib=cap, pages=len(pages), touched_frames=len(samples),
                           mean_saved=round(size - sum(samples) / len(samples)), min_saved=size - max(samples),
                           max_saved=size - min(samples), full_frames=samples.count(size))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("log", type=Path)
    print(json.dumps(list(report(parser.parse_args().log)), indent=2))
