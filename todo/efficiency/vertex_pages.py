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


def co_visibility(source, frames, steps):
    """Learn a page order from the first half, evaluate only the second.

    This estimates potential locality on a repeated camera path. It never
    feeds camera-derived ordering back into the editor or the kit.
    """
    runs = [tuple(span) for span in source["ranges"]]
    size = source["bytes"]
    if not partition(size, runs, size):
        return
    signature = dict.fromkeys(runs, 0)
    order = sorted(steps)
    half = len(order) // 2
    for i, frame in enumerate(order[:half]):
        for span in frames.get(frame, ()):
            key = tuple(span)
            if key not in signature:
                return
            signature[key] |= 1 << i
    later = [frames[f] for f in order[half:] if f in frames]
    if not later or any(tuple(span) not in signature for spans in later for span in spans):
        return
    for cap in (1, 4, 8):
        def simulate(ordered):
            sizes, where = [], {}
            for key in ordered:
                n = key[1] - key[0]
                if not sizes or sizes[-1] + n > cap << 20:
                    sizes.append(0)
                where[key] = len(sizes) - 1
                sizes[-1] += n
            demand = [sum(sizes[i] for i in {where[tuple(span)] for span in spans}) for spans in later]
            return dict(pages=len(sizes), mean_bytes=round(sum(demand) / len(demand)), peak_bytes=max(demand))
        yield dict(source_bytes=size, cap_mib=cap, observed_runs=len(runs), signatures=len(set(signature.values())),
                   evaluation_frames=len(later), authored=simulate(runs),
                   by_visibility=simulate(sorted(runs, key=signature.get)))


def report(path, learn=False):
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
        if learn:
            yield from co_visibility(source, frames, steps)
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
    parser.add_argument("--co-visibility", action="store_true", help="evaluate a first-half visibility ordering on the second half")
    args = parser.parse_args()
    print(json.dumps(list(report(args.log, args.co_visibility)), indent=2))
