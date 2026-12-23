"""Summarize renderer image_event traces as JSON, one report per log file.

Required sets contain visible binding requests after the first settled marker
(by log order), through EOF. Without a marker the whole log is reported and
labelled as such. Rolling windows use consecutive app-frame IDs, including
gaps; harness phase/crossing sample numbers are not app-frame IDs.
Known byte totals are per-key, excluding missing or conflicting sizes. The
trace has no backing identity for deduplicating allocations shared by keys.
Late texture publication totals follow the same settled scope as visible uses.
"""

import argparse
from collections import Counter, defaultdict, deque
import json
from pathlib import Path
import re


EVENT_START = re.compile(r"\bimage_event\s+")
EVENT = re.compile(r"frame=([0-9]+) action=(publish|restore|evict|use|skip) key=([0-9]+) bytes=([0-9]+)")
REFILL = re.compile(r"\bimage_refill frame=([0-9]+) published=([0-9]+) bytes=([0-9]+)\s*$")
UPLOAD = re.compile(r"image_upload key=(\d+) bytes=(\d+) format=(\w+) source=(\w+) shape=(\w+) size=(\d+x\d+x\d+) mips=(\d+) parts=(\d+) content=(\d+)")
SOURCE = re.compile(r"\bimage_source .*? level=0 source_format=(\w+) packed=(true|false) source_bytes=(\d+) format=(\w+) layers=(\d+)")
WRITES = re.compile(r"image_writes bytes=(\d+) parts=(\d+) calls=(\d+)")
DIRECT = re.compile(r"image_direct bytes=(\d+)")
RESIDENCY = re.compile(r"\bresidency (?=\{)")
WARM_SETTLED = re.compile(r"^phase\s+settled(?:\s|$)")
CROSSING = re.compile(r"^\S.*?\s[0-9]+:[0-9]+ at .*?\bheld=(true|false)\b")
CROSSING_ASSERTION = re.compile(r"assertion `left == right` failed: .+ crossing stalled")
ASSERTION_COUNT = re.compile(r"\s*left:\s*([0-9]+)\s*$")
SNAPSHOT_FIELDS = ("phase", "ms", "budget", "gpu_estimate", "textures", "geometry",
                   "targets", "frame_buffers", "texture_count", "texture_pending")


def totals(counts, byte_totals):
    return {action: {"events": counts[action], "bytes": byte_totals[action]}
            for action in ("publish", "restore", "evict", "use", "skip")}


def footprint(keys, sizes):
    known_bytes = 0
    unknown = 0
    for key in keys:
        size = sizes.get(key)
        if size is None:
            unknown += 1
        else:
            known_bytes += size
    return {"keys": len(keys), "known_bytes": known_bytes, "unknown_keys": unknown}


def peak_window(frames, sizes, width):
    """Count each key once in a trailing `width` app-frame interval."""
    active = Counter()
    queue = deque()
    known_bytes = unknown = 0
    peak = None
    max_keys = max_unknown = 0
    for frame, keys in sorted(frames.items()):
        start = frame - width + 1
        while queue and queue[0][0] < start:
            _, expired = queue.popleft()
            for key in expired:
                active[key] -= 1
                if not active[key]:
                    del active[key]
                    size = sizes.get(key)
                    if size is None:
                        unknown -= 1
                    else:
                        known_bytes -= size
        for key in keys:
            if not active[key]:
                size = sizes.get(key)
                if size is None:
                    unknown += 1
                else:
                    known_bytes += size
            active[key] += 1
        queue.append((frame, keys))
        max_keys = max(max_keys, len(active))
        max_unknown = max(max_unknown, unknown)
        if peak is None or (known_bytes, unknown) > (peak["known_bytes"], peak["unknown_keys"]):
            peak = {"start_frame": max(0, start), "end_frame": frame, "keys": len(active),
                    "known_bytes": known_bytes, "unknown_keys": unknown}
    return {"peak_by_known_bytes": peak, "max_keys": max_keys, "max_unknown_keys": max_unknown}


class Trace:
    def __init__(self):
        self.resident = set()
        self.evicted = set()
        self.eviction_frame = {}
        self.ever_visible = set()
        self.refill_age = Counter()
        self.refill_volume = Counter()
        self.requested = set()
        self.waiting = set()
        self.sizes = {}
        self.size_conflicts = set()
        self.frames = defaultdict(set)
        self.counts = Counter()
        self.bytes = Counter()
        self.demand = Counter()
        self.skipped = set()
        self.republishes = Counter()
        self.republished_bytes = Counter()
        self.refill_requests = Counter()

    def begin_measurement(self):
        # Keep pre-settle cache state and size evidence, but reset counters.
        self.frames.clear()
        self.counts.clear()
        self.bytes.clear()
        self.demand.clear()
        self.skipped.clear()
        self.republishes.clear()
        self.republished_bytes.clear()
        self.refill_requests.clear()
        self.refill_age.clear()
        self.refill_volume.clear()

    def event(self, frame, action, key, size):
        self.counts[action] += 1
        self.bytes[action] += size
        if action in ("publish", "restore", "evict"):
            if self.sizes.setdefault(key, size) != size:
                self.size_conflicts.add(key)
        if action in ("publish", "restore"):
            if action == "publish" and key in self.evicted:
                self.republishes[key] += 1
                self.republished_bytes[key] += size
                when, seen = self.eviction_frame[key]
                age = frame - when
                bucket = ("before_first_use" if not seen else "within_8" if age <= 8
                          else "within_32" if age <= 32 else "within_120" if age <= 120 else "later")
                self.refill_age[bucket] += 1
                self.refill_volume[bucket] += size
            self.evicted.discard(key)
            self.eviction_frame.pop(key, None)
            self.resident.add(key)
            self.waiting.discard(key)
        elif action == "evict":
            self.eviction_frame[key] = (frame, key in self.ever_visible)
            self.resident.discard(key)
            self.evicted.add(key)
        elif action == "skip":
            self.skipped.add(key)
        else:
            self.ever_visible.add(key)
            keys = self.frames[frame]
            if key in keys:
                return
            keys.add(key)
            if key not in self.requested:
                self.demand["first_visible_requests"] += 1
                self.requested.add(key)
            if key in self.resident:
                self.demand["resident_uses"] += 1
                return
            kind = "refill" if key in self.evicted else "cold"
            self.demand[f"{kind}_uses"] += 1
            # A pending request can appear in many consecutive frames.
            if key not in self.waiting:
                self.waiting.add(key)
                self.demand[f"{kind}_requests"] += 1
                if kind == "refill":
                    self.refill_requests[key] += 1

    def report(self, top):
        # A later publication can give a size to an earlier nonresident use.
        # Conflicting sizes cannot be assigned unambiguously from this trace.
        sizes = {key: size for key, size in self.sizes.items() if key not in self.size_conflicts}
        required = {key for keys in self.frames.values() for key in keys}
        churn = self.republishes.keys() | self.refill_requests.keys()
        repeated = (key for key in churn if max(self.republishes[key], self.refill_requests[key]) > 1)
        ranked = sorted(repeated, key=lambda key: (-self.republished_bytes[key],
                                                     -self.refill_requests[key], key))
        return {
            "app_frames_with_uses": len(self.frames),
            "required_per_frame": peak_window(self.frames, sizes, 1),
            "required_rolling_8": peak_window(self.frames, sizes, 8),
            "required_rolling_32": peak_window(self.frames, sizes, 32),
            "required_entire": footprint(required, sizes),
            "required_unknown_key_frame_uses": sum(
                key not in sizes for keys in self.frames.values() for key in keys),
            "required_keys_with_conflicting_sizes": len(required & self.size_conflicts),
            "visible_requests": {name: self.demand[name] for name in (
                "first_visible_requests", "resident_uses", "cold_uses", "cold_requests",
                "refill_uses", "refill_requests")},
            "warm_skipped": {"events": self.counts["skip"], "keys": len(self.skipped),
                             "estimated_bytes": self.bytes["skip"]},
            "republishes_after_eviction": {"events": sum(self.republishes.values()),
                                            "bytes": sum(self.republished_bytes.values())},
            "republish_by_gap": {k: {"events": self.refill_age[k], "bytes": self.refill_volume[k]}
                                 for k in ("before_first_use", "within_8", "within_32", "within_120", "later")},
            "biggest_repeated_churn": [
                {"key": key, "known_bytes": sizes.get(key),
                 "refill_requests": self.refill_requests[key], "republishes": self.republishes[key],
                 "republished_bytes": self.republished_bytes[key]}
                for key in ranked[:top]
            ],
            "events": totals(self.counts, self.bytes),
        }


def buffer_summary(rows):
    """For each category compare actual capacity with its own high water.
    Different categories can reach these peaks on different frames.
    """
    if not rows or not all("lanes" in r and "heaps" in r for r in rows):
        return None
    summary = {}
    for group, names in (("lanes", ("vertex", "index", "instance", "uniform", "storage")),
                         ("heaps", ("static_material", "moving_material", "object", "rows"))):
        for i, name in enumerate(names):
            samples = [r[group][i] for r in rows]
            summary[name] = dict(zip(("capacity", "span", "live"), map(max, zip(*samples))))
    summary["peak_cpu_spare"] = max(r["lanes"][5][1] for r in rows)
    summary["peak_cpu_pending"] = max(r["lanes"][5][0] for r in rows)
    summary["peak_other"] = max(r["buffers"] - sum(x[0] for x in r["lanes"][:5] + r["heaps"]) for r in rows)
    summary["peak_buffers"] = max(rows, key=lambda r: r["buffers"])
    return summary


def simultaneous(rows, trace):
    """Device estimates on the same frame. Reservations, retired work and
    graph labels overlap other fields; keep them separate from the totals.
    Reclaimable bytes count unused cache textures and geometry. Byte totals
    sum samples, so the same allocation can contribute on multiple steps.
    """
    if not rows:
        return None
    missing = 0
    for row in rows:
        keys = trace.frames.get(row["frame"])
        if not keys or any(k not in trace.sizes or k in trace.size_conflicts for k in keys):
            missing += 1
        else:
            row["texture_demand"] = sum(trace.sizes[k] for k in keys)
            row["required"] = (row["texture_demand"] + row["geometry_used"] + row["targets"]
                               - row["idle_scratch"] + row["buffers"])
        if "texture_protected" in row and "geometry_unused" in row:
            row["reclaimable"] = row["textures"] - row["texture_protected"] + row["geometry_unused"]
        row["live_estimate"] = (row["textures"] + row["geometry"] + row["targets"] + row["buffers"]
                                + row["bound_only"] + row["workers"][8])
    measured = [r for r in rows if "required" in r]
    reclaimable = [r for r in rows if "reclaimable" in r]
    held = [r for r in rows if r.get("held")]
    held_measured = [r for r in held if "required" in r]
    held_above = sum(r["required"] > r["budget"] for r in held_measured)
    awaiting = [r for r in held if r.get("waiting", 0) > 0]
    finished_candidates = []
    for row in awaiting:
        visible, warm, _, queued, _, running, _, finished, backing = row["workers"][:9]
        if visible and not (warm or queued or running) and finished and backing:
            finished_candidates.append(row)
    return {
        "frames": len(rows), "missing_demand": missing,
        "over_budget": sum(r["required"] > r["budget"] for r in measured),
        "held_steps": {
            "within_budget": len(held_measured) - held_above,
            "above_budget": held_above,
            "unknown_demand": len(held) - len(held_measured),
        },
        "held_texture_waits": {
            "awaiting_textures": len(awaiting),
            "with_finished_candidates_no_warm_queued_or_running": len(finished_candidates),
            "with_at_least_as_many_candidates_as_waits": sum(
                r["workers"][7] >= r["waiting"] for r in finished_candidates),
            "note": ("Worker counts are sampled after each step. They do not match results to waiting "
                     "keys or prove those results were ready when the frame was held."),
        },
        "peak_required": max(measured, key=lambda r: r["required"], default=None),
        "peak_reclaimable": max(reclaimable, key=lambda r: r["reclaimable"], default=None),
        "sample_byte_totals": {
            "required": sum(r["required"] for r in measured),
            "required_samples": len(measured),
            "reclaimable": sum(r["reclaimable"] for r in reclaimable),
            "reclaimable_samples": len(reclaimable),
        },
        "peak_live": max(rows, key=lambda r: r["live_estimate"]),
        "peak_bound_only": max(r["bound_only"] for r in rows),
        "worker_peaks": [max(column) for column in zip(*(r["workers"] for r in rows))],
        "buffer_breakdown": buffer_summary(rows),
    }


def analyze(path, top):
    trace = Trace()
    file_counts = Counter()
    file_bytes = Counter()
    file_skipped = set()
    settled = None
    snapshots = []
    storage = []
    uploads = Counter()
    by_format = Counter()
    sources = defaultdict(Counter)
    signatures = defaultdict(set)
    first = {}
    writes = Counter()
    late_publications = Counter()
    phase_samples = crossing_waits = crossing_holds = 0
    assertion_count = None
    after_assertion = False
    with path.open(encoding="utf-8", errors="replace") as log:
        for number, line in enumerate(log, 1):
            if match := SOURCE.search(line):
                original, packed, size, destination, layers = match.groups()
                route = f"{original} -> {destination}" + (" (packed)" if packed == "true" else "")
                source = sources[route]
                source["loads"] += 1
                source["level_zero_bytes"] += int(size)
                source["layers"] += int(layers)
                continue
            if match := UPLOAD.search(line):
                key, size, fmt, src, shape, extent, mips, parts, content = match.groups()
                key, size = int(key), int(size)
                first.setdefault(key, size)
                uploads[key] += size
                by_format[fmt] += size
                signatures[(fmt, src, extent, mips, content, size)].add(key)
                writes["cached_parts"] += int(parts)
                writes["cache_uploads"] += 1
                continue
            if match := WRITES.search(line):
                size, parts, calls = map(int, match.groups())
                writes["logical_bytes"] += size
                writes["parts"] += parts
                writes["calls"] += calls
                continue
            if match := DIRECT.search(line):
                writes["direct_decode_bytes"] += int(match[1])
                continue
            if match := REFILL.search(line):
                frame, published, size = map(int, match.groups())
                if frame >= 1 << 64:
                    raise ValueError(f"{path}:{number}: invalid image_refill frame")
                late_publications["events"] += 1
                late_publications["published"] += published
                late_publications["bytes"] += size
                continue
            if line.startswith("frame_storage "):
                storage.append(json.loads(line.split(" ", 1)[1]))
                continue
            if start := EVENT_START.search(line):
                match = EVENT.fullmatch(line[start.end():].strip())
                if not match:
                    raise ValueError(f"{path}:{number}: malformed image_event")
                frame, action, key, size = match.groups()
                frame, key, size = int(frame), int(key), int(size)
                if key >= 1 << 64 or (action == "use" and size != 0):
                    raise ValueError(f"{path}:{number}: invalid image_event key or use byte count")
                file_counts[action] += 1
                file_bytes[action] += size
                if action == "skip":
                    file_skipped.add(key)
                trace.event(frame, action, key, size)
                continue

            marker = WARM_SETTLED.match(line)
            if start := RESIDENCY.search(line):
                try:
                    row, _ = json.JSONDecoder().raw_decode(line, start.end())
                except json.JSONDecodeError as error:
                    raise ValueError(f"{path}:{number}: malformed residency JSON: {error.msg}") from error
                snapshots.append({field: row[field] for field in SNAPSHOT_FIELDS if field in row})
                marker = row.get("phase") == "settled"
            if marker and settled is None:
                settled = number
                trace.begin_measurement()
                late_publications.clear()
                phase_samples = crossing_waits = crossing_holds = 0
                assertion_count = None
            elif line.startswith("phase "):
                phase_samples += 1
            elif crossing := CROSSING.match(line):
                crossing_waits += 1
                crossing_holds += crossing[1] == "true"
            if after_assertion and (count := ASSERTION_COUNT.match(line)):
                assertion_count = int(count[1])
            after_assertion = bool(CROSSING_ASSERTION.search(line))

    return {
        "file": str(path),
        "texture_transfers": {
            "whole_run": dict(writes),
            "cache_bytes_by_format": dict(by_format.most_common()),
            "stored_bitmap_inputs": dict(sorted(sources.items())),
            "cache_bytes": sum(uploads.values()),
            "cache_unique_bytes": sum(first.values()),
            "cache_repeat_bytes": sum(uploads.values()) - sum(first.values()),
            "cache_unused_bytes": sum(n for key, n in uploads.items() if key not in trace.requested),
            "possible_duplicate_bytes": sum(signature[-1] * (len(keys) - 1) for signature, keys in signatures.items()),
        } if uploads else None,
        "file_totals": {"events": totals(file_counts, file_bytes), "warm_skipped_keys": len(file_skipped)},
        "scope": "after_first_settled" if settled is not None else "whole_file_no_settled_marker",
        "settled_line": settled,
        "late_texture_publications": {name: late_publications[name] for name in ("events", "published", "bytes")},
        "phase_samples": phase_samples,
        "crossing": {"diagnostic_waits": crossing_waits, "held_pictures": crossing_holds,
                     "assertion_stalls": assertion_count},
        "residency_snapshots": snapshots,
        "simultaneous": simultaneous(storage, trace),
        "texture_pressure": trace.report(top),
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("logs", nargs="+", type=Path)
    parser.add_argument("--top", type=int, default=10, help="maximum repeated-churn keys per log")
    args = parser.parse_args()
    if args.top < 0:
        parser.error("--top must be nonnegative")
    try:
        reports = [analyze(path, args.top) for path in args.logs]
    except (OSError, ValueError) as error:
        parser.exit(1, f"{error}\n")
    print(json.dumps(reports, indent=2))


if __name__ == "__main__":
    main()
