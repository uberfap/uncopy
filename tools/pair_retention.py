"""Review both keep-one scenarios from an existing uncopy pair report (no media I/O)."""
import argparse
from collections import defaultdict
import json
from pathlib import Path
import sys

from validate_pair_report import load, validate


SIDES = ("left", "right")
LIMITS = (
    "This reviews the recorded snapshots, not the current files. No deletion recommendation.",
    "A stream-slot deficit is not missing unique content; a same-role stream is not a content match.",
    "Audio sample equality does not establish packet, timing, metadata, or perceptual equivalence.",
    "Visual and acoustic extents are separate estimates, not continuous verified coverage. "
    "Unconfirmed does not mean unique; acoustic intervals are not stream-indexed.",
    "Quality, subtitle text, attachments, playback defaults, chapters and metadata retention "
    "are not independently tested here.",
)


def maximum_pairs(edges):
    """Cardinality only: choosing one ambiguous assignment would conceal alternatives."""
    graph = defaultdict(list)
    for a, b in edges:
        graph[a].append(b)
    occupied = {}

    def augment(a, seen):
        for b in graph[a]:
            if b in seen:
                continue
            seen.add(b)
            if b not in occupied or augment(occupied[b], seen):
                occupied[b] = a
                return True
        return False

    # The validated profile decodes at most 16 tracks per side.
    return sum(augment(a, set()) for a in graph)


def audio_capacity(section):
    if section["status"] not in ("reported_profile", "incomplete"):
        return {"status": section["status"]}
    edges = section["matches"]
    known = maximum_pairs((e["left_index"], e["right_index"]) for e in edges)
    strict = maximum_pairs((e["left_index"], e["right_index"]) for e in edges
                           if e["equality"] == "samples_and_reported_layout")
    unresolved = sum(e["decode"]["status"] != "decoded" for side in SIDES for e in section[side])
    # Each new edge in a matching beyond known must consume at least one
    # previously undecoded endpoint. Do not materialize wildcard edges.
    ceiling = min(len(section["left"]), len(section["right"]), known + unresolved)
    return {
        "status": section["status"], "known_sample_pairs": known,
        "known_sample_and_layout_pairs": strict, "possible_pairs_upper_bound": ceiling,
    }


def role(stream):
    if stream["kind"] == "video" and stream["attached_picture"]:
        return "attached_picture"
    return stream["kind"]


def roles(inventory):
    if inventory["status"] != "reported_profile":
        return None
    groups = defaultdict(list)
    for stream in inventory["streams"]:
        groups[role(stream)].append(stream["index"])
    return groups


def audio_format_differences(source, retained):
    """Metadata observations only; never rank quality from rate or channel count."""
    if any(v["status"] != "reported_profile" for v in (source, retained)):
        return None
    own = [s for s in source["streams"] if s["kind"] == "audio"]
    other = [s for s in retained["streams"] if s["kind"] == "audio"]
    result = []
    for field in ("channels", "sample_rate"):
        def read(stream):
            v = stream.get(field)
            return v if type(v) is int and v > 0 else None
        values = [read(stream) for stream in other]
        if not values or None in values:
            continue  # no comparably reported maximum
        highest = max(values)
        for stream in own:
            value = read(stream)
            if value is not None and value > highest:
                result.append({"index": stream["index"], "field": field, "source_value": value,
                               "maximum_reported_in_retained": highest})
    return result


def direction(report, source, kept, capacity):
    inventories = report["track_inventory"]
    src, dst = roles(inventories[source]), roles(inventories[kept])
    inventory = {side: inventories[side]["status"] for side in (source, kept)}
    deficits = []
    if src is not None:
        for kind, indices in sorted(src.items()):
            other = None if dst is None else dst.get(kind, [])
            deficits.append({
                "role": kind, "source_indices": sorted(indices),
                "kept_count": None if other is None else len(other),
                "minimum_without_separate_reported_role_slot":
                    None if other is None or kind == "unknown" else max(0, len(indices) - len(other)),
            })
    audio = report["decoded_audio_tracks"]
    pairing = dict(capacity)
    if "known_sample_pairs" in capacity:
        pairing["source_tracks"] = len(audio[source])
        pairing["at_least_without_distinct_sample_pair"] = len(audio[source]) - capacity["possible_pairs_upper_bound"]
        details = pairing["source_details"] = []
        for row in audio[source]:
            finding = row["finding"]
            item = {"index": row["index"], "decode": row["decode"]["status"], "status": finding["status"]}
            if finding["status"] == "equal_samples":
                item["counterparts"] = [{"index": m["index"], "equality": m["equality"]}
                                       for m in finding["counterparts"]]
            details.append(item)
    timelines = {}
    for medium in ("visual", "acoustic"):
        c = report["coverage"][source][medium]
        timelines[medium] = {
            "scope": c["scope"], "duration_seconds": c["duration_seconds"],
            "observed_seconds": None if c["scope"] == "not_requested" else c["observed_seconds"],
            "ambiguous_seconds": None if c["scope"] == "not_requested" else c["ambiguous_seconds"],
            "unconfirmed_seconds": c["unconfirmed_seconds"],
            "unconfirmed_ranges": [[s["start_seconds"], s["end_seconds"]] for s in c["spans"]
                                   if s["status"] == "unconfirmed"] if c["duration_seconds"] is not None else None,
        }
    return {
        "retained": kept, "reviewed_against_retained": source, "inventory_status": inventory,
        "role_slots": None if src is None else deficits,
        "audio_pairing": pairing, "original_estimated_coverage": timelines,
        "higher_reported_audio_formats": audio_format_differences(inventories[source], inventories[kept]),
    }


def review(report):
    validate(report)
    same = (report["left"]["size_bytes"] == report["right"]["size_bytes"]
            and report["left"]["blake3"].lower() == report["right"]["blake3"].lower())
    capacity = audio_capacity(report["decoded_audio_tracks"])
    return {
        "format": "uncopy.retention-review", "schema_version": 1,
        "source_snapshots": {s: {k: report[s][k] for k in ("path", "size_bytes", "blake3")} for s in SIDES},
        "same_reported_size_and_blake3": same,
        "directions": [direction(report, s, k, capacity) for s, k in (("right", "left"), ("left", "right"))],
        "limitations": list(LIMITS),
    }


def text_review(r):
    lines = ["Directional pair review (recorded evidence only)"]
    for s, snapshot in r["source_snapshots"].items():
        lines.append(f"{s}: {json.dumps(snapshot['path'])}")
    if r["same_reported_size_and_blake3"]:
        lines.append("The two recorded file snapshots have identical size and BLAKE3.")
    else:
        lines.append("The recorded file snapshots differ in size or BLAKE3.")
    for d in r["directions"]:
        s, k = d["reviewed_against_retained"], d["retained"]
        lines.append(f"\nKeep {k} only: evidence about {s}")
        lines.append(f"  Inventories: {s} {d['inventory_status'][s]}, {k} {d['inventory_status'][k]}.")
        for group in d["role_slots"] or []:
            n, m = len(group["source_indices"]), group["kept_count"]
            deficit = group["minimum_without_separate_reported_role_slot"]
            indices = ", ".join(f"#{i}" for i in group["source_indices"][:8])
            if n > 8:
                indices += ", …"
            lines.append(f"  {group['role']}: {n} in {s} ({indices}), {m if m is not None else 'unknown'} in {k}."
                         + (f" At least {deficit} without a separate reported {k} slot." if deficit else ""))
        for observed in d["higher_reported_audio_formats"] or []:
            units = "channels" if observed["field"] == "channels" else "Hz"
            lines.append(f"  {s} audio #{observed['index']} reports {observed['source_value']} {units}; "
                         f"the highest reported in {k} is {observed['maximum_reported_in_retained']} {units}.")
        audio = d["audio_pairing"]
        if "known_sample_pairs" in audio:
            lines.append(f"  Decoded audio ({audio['status']}): {audio['known_sample_pairs']} distinct "
                         f"sample-equal pair(s), {audio['known_sample_and_layout_pairs']} with matching reported layouts.")
            if audio["at_least_without_distinct_sample_pair"]:
                lines.append(f"  At least {audio['at_least_without_distinct_sample_pair']} of {audio['source_tracks']} "
                             f"{s} audio track(s) cannot be individually paired under this decoded-sample profile.")
            for track in audio["source_details"]:
                matches = ", ".join(f"#{m['index']}" for m in track.get("counterparts", []))
                lines.append(f"    #{track['index']}: {track['status']}"
                             + (f" ({k} {matches})" if matches else f" ({track['decode']})"))
        else:
            lines.append(f"  Decoded audio: {audio['status']}.")
        for medium, c in d["original_estimated_coverage"].items():
            lines.append(f"  {medium.capitalize()} estimates: {c['scope']}."
                         + (f" Observed {c['observed_seconds']:.3f}s including {c['ambiguous_seconds']:.3f}s ambiguous."
                            if c["observed_seconds"] is not None else ""))
            gaps = c["unconfirmed_ranges"]
            if gaps is not None:
                display = ", ".join(f"{a:.3f}–{b:.3f}s" for a, b in gaps[:8])
                if len(gaps) > 8:
                    display += ", …"
                suffix = f" ({display})" if display else ""
                lines.append(f"    Unconfirmed: {c['unconfirmed_seconds']:.3f}s{suffix}.")
            elif c["scope"] != "not_requested":
                lines.append("    Unconfirmed total unknown (no complete timeline).")
    return "\n".join([*lines, "", *r["limitations"]])


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("report", type=Path)
    parser.add_argument("--json", action="store_true", help="emit the directional review as JSON")
    args = parser.parse_args()
    try:
        result = review(load(args.report))
    except (OSError, ValueError, TypeError, KeyError, IndexError, OverflowError,
            RecursionError, AttributeError) as error:
        print(f"Invalid pair report: {error}", file=sys.stderr)
        return 1
    print(json.dumps(result, indent=2, allow_nan=False) if args.json else text_review(result))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
