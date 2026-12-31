#!/usr/bin/env python3
"""Compare schema-1 evidence reports and evaluate exhaustively labeled pairs."""
import argparse
from collections import Counter, defaultdict, deque
import json
import math
import sys


def require(condition, message):
    if not condition:
        raise ValueError(message)


def finite(value):
    require(type(value) in (int, float) and math.isfinite(value), "expected finite number")
    return value


def span(value):
    start, end = map(finite, value)
    require(0 <= start < end, "interval must have positive duration and nonnegative start")
    return start, end


def pair_key(left, right):
    require(isinstance(left, str) and isinstance(right, str) and left and right
            and left != right, "expected two distinct nonempty report paths")
    return tuple(sorted((left, right)))


def interval(value):
    return span((value["start_seconds"], value["end_seconds"]))


def invert_transform(value):
    return {"Rotate90Clockwise": "Rotate270Clockwise",
            "Rotate270Clockwise": "Rotate90Clockwise"}.get(value, value)


def alignment(left, right, a, b, rate, offset, transform=None, spatial=None):
    key = pair_key(left, right)
    rate, offset = finite(rate), finite(offset)
    require(rate != 0, "alignment rate must be nonzero")
    if left != key[0]:
        a, b = b, a
        rate, offset = 1 / rate, -offset / rate
        transform = invert_transform(transform)
    return key, (a, b, rate, offset, transform, spatial)


def predicted(item):
    key, align = alignment(
        item["left"], item["right"], interval(item["left_interval"]),
        interval(item["right_interval"]), item["rate"], item["offset_seconds"],
        item["transform"], item["spatial_match"])
    return key, (align, finite(item["review"]["score"]))


def read_json(path):
    with open(path, encoding="utf-8-sig") as file:
        return json.load(file)


def report_schema(report):
    require(report["schema_version"] == 1, "unsupported report schema")
    require(report["visual_evidence_only"] is True, "expected visual evidence report")
    return report


def canonical(value):
    return json.dumps(value, sort_keys=True, ensure_ascii=True, allow_nan=False)


def independent_pass(report, key):
    # A missing pass is distinct from a completed search with zero hits.
    if key not in report:
        return None, []
    data = report[key]
    require(isinstance(data, dict), f"invalid {key} pass")
    matches = data.get("matches")
    require(isinstance(matches, list) and all(isinstance(m, dict) for m in matches),
            f"invalid {key} matches")
    metadata = {k: v for k, v in data.items()
                if k not in ("matches", "elapsed_seconds", "normalized_bytes", "timings")}
    return metadata, matches


# These counters change what may be inferred from absent ordinary records.
# Work counters such as posting visits, pruning and elapsed time remain
# diagnostic only. Treat an absent new optional top-level counter as zero
# for older exports; an explicit invalid value is never treated as zero.
LIMIT_COUNTERS = ("suppressed_lookups", "suppressed_rate_groups", "withheld_fine_motion_runs",
                  "withheld_crop_motion_runs", "withheld_crop_boundary_runs")
OUTCOME_COUNTERS = ("multiscale_motion_rescues", "crop_multiscale_motion_rescues",
                    "refined_crop_boundaries")
BOUNDED_SECTIONS = {
    "saturation_replay": {
        "flags": ("unresolved",),
        "limits": ("skipped_long_queries", "skipped_target_pairs", "skipped_existing_pairs",
                   "skipped_budget_pairs", "truncated_pairs", "truncated_texture_anchor_pairs",
                   "truncated_residual_anchor_passes", "rejected_fine_motion_runs"),
        "outcomes": ("added_matches", "redundant_matches", "triggered_short_clips", "triggered_long_clips"),
    },
    "crop_adaptive": {
        "flags": ("unresolved", "budget_limited"),
        "limits": ("uninspected_sources", "uninspected_target_clips", "truncated_matches", "skipped_pairs",
                   "suppressed_lookups", "truncated_regions", "skipped_seeds", "rejected_motion_runs"),
        "outcomes": ("added_matches", "sampling_hz"),
    },
}


def scope_metadata(report):
    values, limits = {}, {}

    def counter(key, value, limited=False):
        require(type(value) is int and value >= 0, f"invalid scope counter: {key}")
        values[key] = value
        if limited and value:
            limits[key] = value

    def flag(key, value):
        require(type(value) is bool, f"invalid scope flag: {key}")
        values[key] = value
        if value:
            limits[key] = value

    for key in LIMIT_COUNTERS + OUTCOME_COUNTERS:
        counter(key, report.get(key, 0), key in LIMIT_COUNTERS)
    flag("paths_may_be_lossy", report.get("paths_may_be_lossy", False))
    for key, fields in BOUNDED_SECTIONS.items():
        if key not in report:
            continue
        data = report[key]
        require(isinstance(data, dict), f"invalid {key} evidence")
        values[key + ".present"] = True
        for name in fields["flags"]:
            flag(key + "." + name, data.get(name))
        for name in fields["limits"] + fields["outcomes"]:
            counter(key + "." + name, data.get(name, 0), name in fields["limits"])
    return values, limits


def compare(old, new):
    """Compare evidence as multisets; never compare changed pruning counters as invariants."""
    old, new = map(report_schema, (old, new))
    changes = {}
    diagnostic_changes = {}

    def compare_records(key, left, right):
        a, b = Counter(map(canonical, left)), Counter(map(canonical, right))
        removed, added = a - b, b - a
        if removed or added:
            changes[key] = {
                "removed": sum(removed.values()), "added": sum(added.values()),
                "removed_examples": [json.loads(k) for k in sorted(removed)[:3]],
                "added_examples": [json.loads(k) for k in sorted(added)[:3]],
            }

    for key in ("videos", "partial_videos", "timeline_recovered", "matches", "issues"):
        def evidence(record):
            if key == "partial_videos":
                return {k: v for k, v in record.items() if k != "reason"}
            if key == "issues":
                return record["path"]
            return record
        if key in ("partial_videos", "issues"):
            raw_a, raw_b = (Counter(map(canonical, r[key])) for r in (old, new))
            if raw_a != raw_b:
                diagnostic_changes[key] = {"removed": sum((raw_a - raw_b).values()),
                                           "added": sum((raw_b - raw_a).values())}
        compare_records(key, map(evidence, old[key]), map(evidence, new[key]))

    for key in ("photometric", "reverse", "rotation", "local"):
        before, after = independent_pass(old, key), independent_pass(new, key)
        if before[0] != after[0]:
            changes[key] = {"before": before[0], "after": after[0]}
        compare_records(key + ".matches", before[1], after[1])

    if old["sampling_hz"] != new["sampling_hz"]:
        changes["sampling_hz"] = {"before": old["sampling_hz"], "after": new["sampling_hz"]}
    scope_a, _ = scope_metadata(old)
    scope_b, _ = scope_metadata(new)
    for key in sorted(scope_a.keys() | scope_b.keys()):
        if scope_a.get(key) != scope_b.get(key):
            changes[key] = {"before": scope_a.get(key), "after": scope_b.get(key)}
    fields = ("query_samples", "rgb_comparisons", "offset_candidates", "suppressed_lookups")
    passes = []
    invariant_changes = []
    def by_hz(report):
        rows = report["metrics"]["matching"]
        result = {p["sampling_hz"]: p for p in rows}
        require(len(result) == len(rows), "duplicate matching cadence")
        return result
    a, b = by_hz(old), by_hz(new)
    for hz in sorted(a.keys() | b.keys()):
        before, after = a.get(hz), b.get(hz)
        entry = {"sampling_hz": hz, "before": before, "after": after}
        if before is None or after is None:
            invariant_changes.append({"sampling_hz": hz, "missing_pass": True})
        else:
            for field in fields:
                if before[field] != after[field]:
                    invariant_changes.append({"sampling_hz": hz, "field": field,
                                              "before": before[field], "after": after[field]})
            old_time = before["index_seconds"] + before["query_seconds"]
            new_time = after["index_seconds"] + after["query_seconds"]
            entry["matching_speedup"] = old_time / new_time if new_time > 0 else None
            pruned = after.get("tree_pruned_memberships", 0)
            leaf = after.get("tree_leaf_memberships", 0)
            entry["pruned_membership_fraction"] = pruned / (pruned + leaf) if pruned + leaf else None
        passes.append(entry)
    return {"before_version": old["uncopy_version"], "after_version": new["uncopy_version"],
            "evidence_equal": not changes, "evidence_changes": changes,
            "diagnostic_changes": diagnostic_changes,
            "invariant_counter_changes": invariant_changes, "matching_passes": passes,
            "note": "Posting counters changed semantics in alpha.9 and return to the alpha.8 meaning in alpha.10 onward; tree fractions count band memberships, not unique candidates."}


def review_groups(report, details=False):
    """Reconstruct review groups offline and audit an optional native export."""
    matches = report_schema(report)["matches"]
    pairs = defaultdict(list)
    ranges = []
    ranks = []
    for i, item in enumerate(matches):
        pair_key(item["left"], item["right"])
        pairs[item["left"], item["right"]].append(i)
        ranges.append((interval(item["left_interval"]), interval(item["right_interval"])))
        rank = item["review"]["pair_rank"]
        require(type(rank) is int and rank > 0, "expected positive pair rank")
        ranks.append(rank)

    def union_seconds(members, side):
        total, end = 0.0, 0.0
        for a, b in sorted(ranges[i][side] for i in members):
            total += max(0.0, b - max(a, end))
            end = max(end, b)
        return total

    expected = []
    for _, indices in sorted(pairs.items()):
        # Build a sparse overlap graph, then walk it (independent of the
        # Rust disjoint-set implementation). Farthest-end edges suffice.
        links = {i: [] for i in indices}
        for side in (0, 1):
            owner, farthest = None, -1.0
            for i in sorted(indices, key=lambda i: (ranges[i][side][0], i)):
                start, end = ranges[i][side]
                end -= 0.25
                if end <= start:
                    continue
                if start < farthest:
                    links[i].append(owner)
                    links[owner].append(i)
                if end > farthest:
                    owner, farthest = i, end
        visited = set()
        groups = []
        for i in indices:
            if i in visited:
                continue
            visited.add(i)
            stack, members = [i], []
            while stack:
                node = stack.pop()
                members.append(node)
                for other in links[node]:
                    if other not in visited:
                        visited.add(other)
                        stack.append(other)
            members.sort()
            representative = min(members, key=lambda j: (ranks[j], j))
            groups.append({
                "representative_match_index": representative,
                "top_rank_count": sum(ranks[j] == ranks[representative] for j in members),
                "left_union_seconds": union_seconds(members, 0),
                "right_union_seconds": union_seconds(members, 1),
                "member_match_indices": members,
            })
        expected.extend(sorted(groups, key=lambda g: (
            ranks[g["representative_match_index"]], g["representative_match_index"])))

    exported = report.get("review_groups")
    valid = None
    if exported is not None:
        require(isinstance(exported, list), "review_groups must be an array")
        by_rep = {g["representative_match_index"]: g for g in expected}
        seen = set()
        valid = len(exported) == len(expected)
        for group in exported:
            rep = group["representative_match_index"]
            want = by_rep.get(rep)
            if type(rep) is not int or rep in seen or want is None:
                valid = False
                continue
            seen.add(rep)
            for key in ("member_match_indices", "top_rank_count"):
                if canonical(group[key]) != canonical(want[key]):
                    valid = False
            for key in ("left_union_seconds", "right_union_seconds"):
                if not math.isclose(finite(group[key]), want[key], rel_tol=1e-10, abs_tol=1e-8):
                    valid = False
        valid = valid and len(seen) == len(expected)
    result = {
        "match_count": len(matches), "pair_count": len(pairs),
        "group_count": len(expected),
        "singleton_groups": sum(len(g["member_match_indices"]) == 1 for g in expected),
        "largest_group": max((len(g["member_match_indices"]) for g in expected), default=0),
        "groups_with_top_rank_ties": sum(g["top_rank_count"] > 1 for g in expected),
        "native_export_matches": valid,
    }
    if details:
        result["review_groups"] = expected
    return result


def iou(a, b):
    overlap = max(0, min(a[1], b[1]) - max(a[0], b[0]))
    return overlap / ((a[1] - a[0]) + (b[1] - b[0]) - overlap)


def compatible(pred, truth, minimum_iou, tolerance):
    a, b, rate, offset, transform, spatial = pred
    x, y, expected_rate, expected_offset, expected_transform, expected_spatial = truth
    if iou(a, x) < minimum_iou or iou(b, y) < minimum_iou:
        return False
    if expected_transform is not None and transform != expected_transform:
        return False
    if expected_spatial is not None and spatial != expected_spatial:
        return False
    # Compare both endpoints of the common left interval, rather than raw
    # offset (which is poorly conditioned for rate changes late in a video).
    if rate * expected_rate <= 0:
        return False
    return all(abs((rate - expected_rate) * t + offset - expected_offset) <= tolerance
               for t in (max(a[0], x[0]), min(a[1], x[1])))


def maximum_matching(edges):
    """Cardinality-optimal one-to-one assignment via iterative augmenting paths."""
    owner, assigned = {}, {}
    for root in range(len(edges)):
        queue = deque([root])
        seen = {root}
        parent = {}
        free = None
        while queue and free is None:
            p = queue.popleft()
            for t in edges[p]:
                if t in parent:
                    continue
                parent[t] = p
                if t not in owner:
                    free = t
                    break
                other = owner[t]
                if other not in seen:
                    seen.add(other)
                    queue.append(other)
        while free is not None:
            p = parent[free]
            previous = assigned.get(p)
            owner[free] = p
            assigned[p] = free
            free = previous
    return len(assigned)


def load_labels(manifest):
    require(manifest["schema_version"] == 1, "unsupported label schema")
    labels = {}
    for pair in manifest["pairs"]:
        left, right = pair["left"], pair["right"]
        key = pair_key(left, right)
        require(key not in labels, "duplicate labeled pair: " + repr(key))
        stratum = pair.get("stratum", "all")
        require(isinstance(stratum, str) and stratum, "invalid stratum")
        truths = []
        for truth in pair["intervals"]:
            _, item = alignment(left, right, span(truth["left_interval"]),
                                span(truth["right_interval"]), truth["rate"],
                                truth["offset_seconds"], truth.get("transform"),
                                truth.get("spatial_match"))
            require(item not in truths, "duplicate truth alignment: " + repr(key))
            truths.append(item)
        labels[key] = stratum, truths
    require(labels, "label manifest has no pairs")
    return labels


def measures(counts):
    tp, fp, fn, negatives, alerted = counts
    return {"tp": tp, "fp": fp, "fn": fn,
            "precision": tp / (tp + fp) if tp + fp else None,
            "recall": tp / (tp + fn) if tp + fn else None,
            "negative_pairs": negatives, "negative_pairs_alerted": alerted,
            "negative_pair_false_alert_rate": alerted / negatives if negatives else None}


def evaluate(report, manifest, thresholds, minimum_iou=0.5, tolerance=0.5):
    report_schema(report)
    require(0 < finite(minimum_iou) <= 1, "minimum IoU must be in (0, 1]")
    require(finite(tolerance) >= 0, "time tolerance must be nonnegative")
    thresholds = sorted(set(map(finite, thresholds)))
    require(thresholds, "at least one score threshold is required")
    labels = load_labels(manifest)
    _, scope_limits = scope_metadata(report)
    available = {v["path"] for v in report["videos"]}
    incomplete = {v["path"] for v in report["partial_videos"] + report["issues"]}
    excluded = [{"pair": key, "unavailable_paths": [p for p in key
                 if p not in available or p in incomplete]}
                for key in sorted(labels) if any(p not in available or p in incomplete for p in key)]
    excluded_keys = {tuple(v["pair"]) for v in excluded}
    predictions = defaultdict(list)
    for match in report["matches"]:
        key, value = predicted(match)
        predictions[key].append(value)
    prepared = {}
    for key, (stratum, truths) in labels.items():
        if key in excluded_keys:
            continue
        candidates = predictions[key]
        prepared[key] = (stratum, len(truths), [
            (score, [i for i, t in enumerate(truths) if compatible(p, t, minimum_iou, tolerance)])
            for p, score in candidates])
    curve = []
    for threshold in thresholds:
        totals = [0] * 5
        groups = defaultdict(lambda: [0] * 5)
        for stratum, expected, candidates in prepared.values():
            edges = [edges for score, edges in candidates if score >= threshold]
            tp = maximum_matching(edges)
            counts = [tp, len(edges) - tp, expected - tp,
                      int(expected == 0), int(expected == 0 and bool(edges))]
            for i, value in enumerate(counts):
                totals[i] += value
                groups[stratum][i] += value
        curve.append({"minimum_review_score": threshold, **measures(totals),
                      "strata": {k: measures(v) for k, v in sorted(groups.items())}})
    if scope_limits:
        # Returned predictions and their labels are still factual. Missing
        # results under a globally limited search are unresolved; refuse to
        # present them as a completed recall or cleared-negative result.
        for row in [item for point in curve for item in (point, *point["strata"].values())]:
            row["observed_recall_lower_bound"] = row["recall"]
            row["recall"] = None
            row["unresolved_unmatched_truths"] = row["fn"]
            row["unresolved_negative_pairs"] = row["negative_pairs"] - row["negative_pairs_alerted"]
    return {"version": report["uncopy_version"], "complete": not excluded and not scope_limits,
            "scope_limits": scope_limits,
            "labeled_pairs": len(labels), "scored_pairs": len(prepared),
            "excluded_pairs": excluded,
            "unlabeled_predictions": sum(len(v) for k, v in predictions.items() if k not in labels),
            "excluded_predictions": sum(len(predictions[k]) for k in excluded_keys),
            "minimum_iou_each_side": minimum_iou, "time_tolerance_seconds": tolerance,
            "curve": curve,
            "note": ("Only exhaustively labeled pairs are scored. Review score is not a probability. "
                     "Under global search limits, fn counts unmatched expected records, not conclusive "
                     "negative evidence; scored recall is withheld and the observed bound is shown.")}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    sub = parser.add_subparsers(dest="command", required=True)
    parity = sub.add_parser("compare", help="exact evidence parity and matching telemetry")
    parity.add_argument("baseline")
    parity.add_argument("candidate")
    parity.add_argument("--require-counters", action="store_true")
    parity.add_argument("--require-diagnostics", action="store_true")
    grouping = sub.add_parser("groups", help="reconstruct and audit alignment review groups")
    grouping.add_argument("report")
    grouping.add_argument("--require-export", action="store_true")
    grouping.add_argument("--details", action="store_true")
    accuracy = sub.add_parser("evaluate", help="one-to-one interval precision/recall")
    accuracy.add_argument("report")
    accuracy.add_argument("labels")
    accuracy.add_argument("--threshold", type=float, action="append")
    accuracy.add_argument("--minimum-iou", type=float, default=0.5)
    accuracy.add_argument("--time-tolerance", type=float, default=0.5)
    args = parser.parse_args()
    try:
        if args.command == "compare":
            result = compare(read_json(args.baseline), read_json(args.candidate))
            ok = result["evidence_equal"] and (not args.require_counters or
                                               not result["invariant_counter_changes"]) and (not args.require_diagnostics or
                                               not result["diagnostic_changes"])
        elif args.command == "groups":
            result = review_groups(read_json(args.report), args.details)
            valid = result["native_export_matches"]
            ok = valid is not False and (not args.require_export or valid is True)
        else:
            result = evaluate(read_json(args.report), read_json(args.labels),
                              args.threshold if args.threshold is not None else [0, 1, 2, 4, 8, 16],
                              args.minimum_iou, args.time_tolerance)
            ok = result["complete"]
        print(json.dumps(result, indent=2, allow_nan=False))
        return 0 if ok else 1
    except (OSError, ValueError, KeyError, TypeError, OverflowError) as error:
        print(f"evidence: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
