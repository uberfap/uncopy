"""Validate the public pair-report envelope and cross-references, without media I/O.

This is a structural/semantic consumer check, not an independent verification
of pixels, audio, source hashes or completeness. Unknown additive keys are
allowed; unknown schema versions and broken references are rejected.
"""
import argparse
from collections import Counter
from fractions import Fraction
import json
import math
import re
from pathlib import Path


class InvalidReport(ValueError):
    pass


def require(condition, where):
    if not condition:
        raise InvalidReport(where)


def integer(value, where):
    require(type(value) is int and value >= 0, where)
    return value


def number(value, where):
    require(type(value) in (int, float) and math.isfinite(value), where)
    return value


def close(a, b):
    return math.isclose(a, b, rel_tol=1e-8, abs_tol=1e-6)


def status(obj, allowed, where):
    require(obj["status"] in allowed, where + ".status")
    return obj["status"]


def digest(value, where):
    require(isinstance(value, str) and re.fullmatch(r"[0-9a-fA-F]{64}", value), where)


def unique_indices(values, where):
    require(isinstance(values, list), where)
    result = {integer(i, where) for i in values}
    require(len(result) == len(values), where + ": duplicate index")
    return result


def direct_records(section, sides, where):
    if status(section, {"not_requested", "reported_profile", "incomplete", "scope_unknown"}, where) == "not_requested":
        return {}
    matches = section["evidence"]["matches"]
    records = {}
    for entry in section["direct_records"]:
        index = integer(entry["index"], where)
        require(index < len(matches) and index not in records, where + ": invalid direct record")
        swapped = entry["swapped"]
        require(type(swapped) is bool, where + ": invalid direction")
        record = matches[index]
        require(
            (record["left"], record["right"]) == (sides[1], sides[0]) if swapped
            else (record["left"], record["right"]) == sides,
            where + ": wrong pair or direction",
        )
        records[index] = (record, swapped)
    expected = {
        i for i, record in enumerate(matches)
        if (record["left"], record["right"]) in (sides, sides[::-1])
    }
    require(set(records) == expected, where + ": omitted direct records")
    if "review" in section:
        review = section["review"]
        require(review["profile"] == "original_rank_partition_v1", where + ": unknown review profile")
        require(review["coverage_uses_all_records"] is True, where + ": filtered coverage")
        partitions = [
            unique_indices(review[key], where + "." + key)
            for key in ("priority_indices", "competing_indices", "unranked_indices")
        ]
        require(
            set.union(*partitions) == expected and sum(map(len, partitions)) == len(expected),
            where + ": review partition must cover every record exactly once",
        )
        for index, (record, _) in records.items():
            rank = record["review"]
            integer(rank["pair_rank"], where + ": rank")
            require(type(rank["higher_scored_overlap"]) is bool, where + ": overlap")
            if rank["score"] is not None:
                number(rank["score"], where + ": score")
            group = 2 if rank["pair_rank"] == 0 or rank["score"] is None else int(rank["higher_scored_overlap"])
            require(index in partitions[group], where + ": inconsistent review classification")
    return records


def coverage(value, records, side, modality, caps=None):
    where = f"coverage.{side}.{modality}"
    require(value["scope"] in {"not_requested", "reported_profile", "scope_unknown", "incomplete"}, where)
    duration = value["duration_seconds"]
    if duration is not None:
        require(number(duration, where) > 0, where + ": duration")
    previous = observed = ambiguous = unconfirmed = 0.0
    # Each record must contribute its entire interval, including portions
    # where a second competing alignment is also active.
    extents = {}
    for index, (record, swapped) in records.items():
        original = "right" if (side == "left") == swapped else "left"
        if modality == "visual":
            interval = record[original + "_interval"]
            start = number(interval["start_seconds"], where)
            end = number(interval["end_seconds"], where)
            require(type(record["ambiguous"]) is bool, where + ": ambiguity flag")
        else:
            start = number(record[original + "_start_seconds"], where)
            end = number(start + number(record["duration_seconds"], where), where)
        if caps is not None and index in caps:
            cap = caps[index]
            require(start < cap < end, where + ": invalid trailing edge cap")
            end = cap
        require(0 <= start < end, where + ": invalid evidence interval")
        extents[index] = (start, end)
    reached = {}
    for span in value["spans"]:
        a = number(span["start_seconds"], where)
        b = number(span["end_seconds"], where)
        require(0 <= a < b and a >= previous, where + ": overlapping/invalid span")
        if duration is not None:
            require(close(a, previous) and b <= duration + 1e-6, where + ": nonpartitioned duration")
        previous = b
        refs = unique_indices(span["evidence_indices"], where)
        require(refs <= records.keys(), where + ": dangling evidence index")
        expected_ambiguous = len(refs) > 1
        for index in refs:
            start, end = extents[index]
            require(abs(a - reached.get(index, start)) <= 1e-6 and b <= end + 1e-6,
                    where + ": missing or out-of-range record coverage")
            reached[index] = b
            if modality == "visual":
                expected_ambiguous |= records[index][0]["ambiguous"]
        expected = "unconfirmed" if not refs else "ambiguous" if expected_ambiguous else "observed"
        require(span["status"] == expected, where + ": span status")
        if expected == "unconfirmed":
            require(duration is not None, where + ": gap on unknown timeline")
            unconfirmed += b - a
        else:
            observed += b - a
            if expected == "ambiguous":
                ambiguous += b - a
    require(reached.keys() == records.keys() and
            all(abs(reached[i] - end) <= 1e-6 for i, (_, end) in extents.items()),
            where + ": incomplete record coverage")
    require(all(math.isfinite(v) for v in (observed, ambiguous, unconfirmed)), where + ": overflow")
    require(close(number(value["observed_seconds"], where), observed), where + ": observed total")
    require(close(number(value["ambiguous_seconds"], where), ambiguous), where + ": ambiguous total")
    if duration is None:
        require(value["unconfirmed_seconds"] is None and value["observed_fraction"] is None, where + ": unknown duration")
    else:
        require(close(previous, duration), where + ": missing trailing extent")
        require(close(number(value["unconfirmed_seconds"], where), unconfirmed), where + ": unconfirmed total")
        require(close(number(value["observed_fraction"], where), observed / duration), where + ": fraction")
    if value["scope"] == "not_requested":
        require(not records and not value["spans"] and duration is None, where + ": unexpected evidence")


def pcm_edges(report, records):
    section = report["acoustic"]
    if "pcm_edge_probes" not in section:
        require("probe_capped_coverage" not in section, "acoustic: coverage without edge evidence")
        return
    where = "acoustic.pcm_edge_probes"
    edge = section["pcm_edge_probes"]
    require(section["status"] != "not_requested", where + ": acoustic stage missing")
    require(edge["profile"] == "native_mono_pcm_s16le_decoded_ordinal_trailing_v1"
            and edge["timeline"] == "zero_based_decoded_sample_ordinal", where + ": profile")
    require(edge["continuous_coverage_verified"] is False, where + ": continuous coverage")
    require(type(edge["max_probes"]) is int and edge["max_probes"] == 2
            and type(edge["max_records_considered"]) is int and edge["max_records_considered"] == 16
            and type(edge["max_decode_seconds"]) is int and edge["max_decode_seconds"] == 30, where + ": limits")
    probes = edge["probes"]
    considered = integer(edge["records_considered"], where)
    require(isinstance(probes, list) and len(probes) <= min(2, considered)
            and considered <= min(16, len(records)), where + ": budget")
    require(integer(edge["unprobed_records"], where) == len(records) - len(probes),
            where + ": unprobed count")
    require(edge["scope"] == ("bounded_probe" if probes else "no_eligible_record"),
            where + ": scope")
    # Selection is deterministic and independent of probe outcome: take
    # the first two eligible records among at most 16 direct records.
    expected_indices = []
    expected_considered = 0
    ordered_records = sorted(records.items())
    for index, (record, _) in ordered_records[:16]:
        expected_considered += 1
        length = number(record["duration_seconds"], where)
        starts = [number(record[side + "_start_seconds"], where) for side in ("left", "right")]
        ranges = [(start, start + length) for start in starts]
        if all(end - start >= 0.5 and 0.25 <= end <= 29.75 for start, end in ranges):
            expected_indices.append(index)
            if len(expected_indices) == 2:
                break
    require(considered == expected_considered
            and [probe["record_index"] for probe in probes] == expected_indices,
            where + ": inconsistent record selection")
    # Any cap must reproduce a pair of observed native sample differences
    # at one interior position in each estimated record.
    permitted = {}
    seen = set()
    native_identity = None
    for probe in probes:
        index = integer(probe["record_index"], where)
        require(index in [i for i, _ in ordered_records[:considered]] and index not in seen,
                where + ": dangling/repeated record index")
        seen.add(index)
        record, swapped = records[index]
        duration = number(record["duration_seconds"], where)
        starts = [number(record[side + "_start_seconds"], where)
                  for side in (("right", "left") if swapped else ("left", "right"))]
        ends = [start + duration for start in starts]
        require(duration >= 0.5 and all(end - start >= 0.5 and 0.25 <= end <= 29.75 for start, end in zip(starts, ends)),
                where + ": ineligible check")
        for side, end in zip(("left", "right"), ends):
            require(abs(number(probe[side + "_estimated_end_seconds"], where) - end) <= 1e-9,
                    where + ": estimated end")
        result = probe["evidence"]
        kind = status(result, {"sample_difference_observed", "no_difference_in_window", "inconclusive"}, where)
        rate = probe["sample_rate"]
        samples = [probe[side + "_start_sample"] for side in ("left", "right")]
        if rate is None:
            require(all(probe[side + "_stream_index"] is None for side in ("left", "right"))
                    and samples == [None, None] and kind == "inconclusive",
                    where + ": missing native provenance")
        else:
            require(8000 <= integer(rate, where) <= 192000, where + ": sample rate")
            identity = (rate, *(integer(probe[side + "_stream_index"], where)
                                for side in ("left", "right")))
            require(native_identity is None or native_identity == identity,
                    where + ": inconsistent native stream identity across probes")
            native_identity = identity
            for side, stream_index in zip(("left", "right"), identity[1:]):
                inventory = report["track_inventory"][side]
                if inventory["status"] != "reported_profile":
                    continue
                audio = [stream for stream in inventory["streams"]
                         if stream["kind"] == "audio"]
                require(len(audio) == 1, where + ": requires one audio stream")
                stream = audio[0]
                require(integer(stream["index"], where) == stream_index
                        and stream["codec"] == "pcm_s16le"
                        and integer(stream["channels"], where) == 1
                        and integer(stream["sample_rate"], where) == rate,
                        where + ": inconsistent native stream inventory")
        if samples == [None, None]:
            require(kind == "inconclusive", where + ": missing window")
        else:
            require(rate is not None, where + ": missing rate")
            half = rate // 4
            for sample, end in zip(samples, ends):
                integer(sample, where)
                require(sample + 2 * half <= rate * 30
                        and abs(sample + half - end * rate) <= 0.500001, where + ": window")
            require(abs(samples[1] - samples[0] - (ends[1] - ends[0]) * rate) <= 1e-6,
                    where + ": nonintegral offset")
        if kind == "inconclusive":
            require(isinstance(result["reason"], str) and result["reason"],
                    where + ": missing reason")
            continue
        if kind == "no_difference_in_window":
            for side, sample in zip(("left", "right"), samples):
                require(integer(result[side + "_end_sample_exclusive"], where)
                        == sample + 2 * half, where + ": checked horizon")
            continue
        differences = [integer(result[side + "_first_different_sample"], where)
                       for side in ("left", "right")]
        relative = [different - sample for different, sample in zip(differences, samples)]
        require(relative[0] == relative[1] and rate // 32 <= relative[0] < 2 * half,
                where + ": unpaired or out-of-window difference")
        times = tuple(v / rate for v in differences)
        if all(start < time < end for start, time, end in zip(starts, times, ends)):
            permitted[index] = times

    caps = {}
    for cap in edge["applied_end_caps"]:
        index = integer(cap["record_index"], where)
        require(index in permitted and index not in caps, where + ": unsupported cap")
        times = tuple(number(cap[side + "_end_seconds"], where) for side in ("left", "right"))
        require(all(abs(a - b) <= 1e-9 for a, b in zip(times, permitted[index])),
                where + ": cap must equal the observed sample ordinal")
        caps[index] = times
    require(caps.keys() == permitted.keys(), where + ": omitted eligible cap")
    has_capped = "probe_capped_coverage" in section
    require(has_capped == bool(caps), where + ": missing/unexpected capped view")
    if has_capped:
        capped = section["probe_capped_coverage"]
        require(isinstance(capped, dict), where + ": malformed capped view")
        require(capped["profile"] == "shorten_only_on_observed_native_pcm_difference_v1"
                and capped["continuous_coverage_verified"] is False, where + ": capped view profile")
        for i, side in enumerate(("left", "right")):
            original = report["coverage"][side]["acoustic"]
            require(capped[side]["scope"] == original["scope"]
                    and capped[side]["duration_seconds"] == original["duration_seconds"],
                    where + ": changed scope/duration")
            coverage(capped[side], records, side, "acoustic",
                     {index: ends[i] for index, ends in caps.items()})


def timestamps(values, where):
    result = []
    for value in values:
        pts = value["pts"]
        require(type(pts) is int, where + ": PTS")
        num = integer(value["time_base_num"], where)
        den = integer(value["time_base_den"], where)
        require(num > 0 and den > 0, where + ": time base")
        result.append(Fraction(pts * num, den))
    require(all(a < b for a, b in zip(result, result[1:])), where + ": timestamp order")
    return result


def assignment(value, query, target, accepted):
    where = "spatial.assignment"
    indices = value["paired_target_indices"]
    unique_indices(indices, where)
    require(len(indices) == len(query), where + ": length")
    require(indices == sorted(indices) and all(i < len(target) for i in indices), where + ": target index")
    offset = number(value["offset_seconds"], where)
    error = max(abs(float(target[i] - q) - offset) for q, i in zip(query, indices))
    require(close(number(value["max_time_error_seconds"], where), error), where + ": timing residual")
    sequence = value["sequence"]
    require(sequence["accepted"] is accepted, where + ": verdict")
    require(len(sequence["frames"]) == len(query), where + ": frame count")
    require(len(sequence["transitions"]) == len(query) - 1, where + ": transition count")
    require(all(frame["accepted"] is True for frame in sequence["frames"]), where + ": failed pixel frame")
    require(sequence["agreeing_transitions"] == sum(t["accepted"] is True for t in sequence["transitions"]), where + ": motion count")
    require(sequence["contradictory_transitions"] == sum(t["contradictory"] is True for t in sequence["transitions"]), where + ": contradiction count")
    if accepted:
        require(sequence["contradictory_transitions"] == 0, where + ": contradictory verified sequence")


def spatial(section):
    require(section.get("continuous_coverage", False) is False, "spatial: continuous coverage")
    if status(section, {"not_requested", "unavailable", "reported_profile", "incomplete"}, "spatial") in {"not_requested", "unavailable"}:
        return
    require(section["continuous_coverage"] is False, "spatial: sampled evidence cannot certify coverage")
    require((section["query_side"], section["target_side"]) == ("left", "right"), "spatial: direction")
    query = timestamps(section["query_times"], "spatial.query_times")
    request = section["request"]
    require(section["time_origin"] == "normalized_ffmpeg_filter_pts", "spatial: time origin")
    require(5 <= len(query) <= 32 and len(query) == integer(request["query_samples"], "spatial.query_samples"), "spatial: query size")
    require(len(query) <= integer(request["target_frame_limit"], "spatial.frame_limit") <= 256, "spatial: frame limit")
    require(1 <= integer(request["attempt_limit"], "spatial.attempt_limit") <= 32
            and len(section["attempts"]) <= request["attempt_limit"], "spatial: attempt limit")
    stats = Counter()
    for index, attempt in enumerate(section["attempts"]):
        require(integer(attempt["index"], "spatial.index") == index, "spatial: candidate index")
        outcome = attempt["outcome"]
        kind = status(outcome, {"verified", "rejected", "unaligned", "unavailable", "decode_failed", "refinement_failed", "budget_skipped"}, "spatial.outcome")
        stats[{"unavailable": "failed", "decode_failed": "failed", "refinement_failed": "failed", "budget_skipped": "skipped"}.get(kind, kind)] += 1
        if kind not in {"verified", "rejected", "unaligned"}:
            continue
        target = timestamps(outcome["target_times"], "spatial.target_times")
        require(len(target) <= section["request"]["target_frame_limit"], "spatial: target budget")
        best = outcome["best"]
        require((best is not None) == (kind == "verified"), "spatial: best/verdict mismatch")
        if best is not None:
            model = best["model"]
            a, b, _, _ = (number(model[k], "spatial.model") for k in ("a", "b", "tx", "ty"))
            require(0 < math.hypot(a, b) < math.inf, "spatial: invalid similarity")
            assignment(best["assignment"], query, target, True)
        for model in outcome["models"]:
            for key in ("best", "best_rejected"):
                if model[key] is not None:
                    assignment(model[key], query, target, key == "best")
    require((section["status"] == "incomplete") == bool(stats["failed"] or stats["skipped"]), "spatial: scope")
    for key in ("verified", "rejected", "unaligned", "failed", "skipped"):
        require(integer(section["stats"][key], "spatial.stats") == stats[key], "spatial: outcome count")


def tracks(report):
    inventories = {}
    for side in ("left", "right"):
        inventory = report["track_inventory"][side]
        if status(inventory, {"not_requested", "unavailable", "reported_profile"}, "track_inventory") == "reported_profile":
            values = inventory["streams"]
            unique_indices([v["index"] for v in values], "track_inventory")
            inventories[side] = {v["index"]: v for v in values}
            for stream in values:
                require(stream["kind"] in {"audio", "video", "subtitle", "attachment", "data", "unknown"}
                        and type(stream["attached_picture"]) is bool, "invalid stream role")
    findings = report["track_findings"]
    if status(findings, {"not_requested", "unavailable", "reported_profile"}, "track_findings") == "reported_profile":
        require(len(inventories) == 2, "track findings require both inventories")
        same = all(report["left"][key] == report["right"][key] for key in ("size_bytes", "blake3"))
        require(findings["same_file_content"] is same, "track findings: false file identity")
        require(not same or inventories["left"] == inventories["right"], "track findings: inconsistent identical inventories")
        for side, other in (("left", "right"), ("right", "left")):
            require(unique_indices([v["index"] for v in findings[side]], "track_findings") == inventories[side].keys(), "track findings: inventory mismatch")
            for entry in findings[side]:
                finding = entry["finding"]
                stream = inventories[side][entry["index"]]
                if same:
                    expected = "same_file_content"
                elif stream["kind"] == "unknown":
                    expected = "unknown_kind"
                else:
                    indices = {i for i, s in inventories[other].items() if
                               (s["kind"], s["attached_picture"]) == (stream["kind"], stream["attached_picture"])}
                    expected = "counterparts_unverified" if indices else "no_same_kind_stream_reported"
                    if indices:
                        require(unique_indices(finding["indices"], "track_finding") == indices, "track finding: incomplete or wrong counterparts")
                require(finding["status"] == expected, "track finding: incompatible conclusion")
    audio = report["decoded_audio_tracks"]
    if status(audio, {"not_requested", "unavailable", "reported_profile", "incomplete"}, "decoded_audio_tracks") in {"not_requested", "unavailable"}:
        return
    require(len(inventories) == 2, "audio tracks require both inventories")
    require(audio["profile"] == "native_rate_channels_f64le_sha256", "audio: unknown decode profile")
    limit = integer(audio["limit_per_side"], "audio.limit")
    require(1 <= limit <= 16, "audio: invalid limit")
    entries = {}
    decoded = {}
    for side in ("left", "right"):
        values = audio[side]
        expected = {i for i, stream in inventories[side].items() if stream["kind"] == "audio"}
        require(unique_indices([v["index"] for v in values], "decoded_audio_tracks") == expected, "audio track inventory mismatch")
        entries[side] = {v["index"]: v for v in values}
        decoded[side] = {}
        for position, entry in enumerate(values):
            decode = entry["decode"]
            require((decode["status"] == "budget_skipped") == (position >= limit), "audio: inconsistent budget")
            if status(decode, {"decoded", "unsupported_metadata", "failed", "budget_skipped"}, "audio.decode") == "decoded":
                digest(decode["sha256"], "audio.sha256")
                require(decode["sha256"].lower() != "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855", "audio: empty samples")
                stream = inventories[side][entry["index"]]
                require(all(decode[k] == stream[k] for k in ("sample_rate", "channels", "channel_layout")), "audio: inventory mismatch")
                decoded[side][entry["index"]] = decode
                require(integer(decode["sample_rate"], "audio.sample_rate") > 0 and integer(decode["channels"], "audio.channels") > 0, "audio metadata")
    complete = {side: len(decoded[side]) == len(entries[side]) for side in entries}
    require((audio["status"] == "reported_profile") == all(complete.values()), "audio: inconsistent scope")
    # At most 16 x 16 decoded tracks. Reconstruct the complete equality
    # relation so mutually consistent omissions cannot become negatives.
    matches = set()
    for a, left in decoded["left"].items():
        for b, right in decoded["right"].items():
            if any(left[k] != right[k] for k in ("sha256", "sample_rate", "channels")):
                continue
            la, ra = left["channel_layout"], right["channel_layout"]
            if la is not None and ra is not None and la != ra:
                continue
            kind = "samples_layout_unknown" if la is None or ra is None else "samples_and_reported_layout"
            matches.add((a, b, kind))
    hits = {(integer(m["left_index"], "audio.left"), integer(m["right_index"], "audio.right"), m["equality"])
            for m in audio["matches"]}
    require(len(hits) == len(audio["matches"]) and hits == matches, "audio: inconsistent matches")
    for side, other in (("left", "right"), ("right", "left")):
        for i, entry in entries[side].items():
            finding = entry["finding"]
            expected = {(b if side == "left" else a, k) for a, b, k in matches if (a if side == "left" else b) == i}
            if expected:
                require(finding["status"] == "equal_samples", "audio: hidden match")
                actual = {(integer(m["index"], "audio.counterpart"), m["equality"]) for m in finding["counterparts"]}
                require(actual == expected and len(actual) == len(finding["counterparts"]), "audio: inconsistent directional matches")
            else:
                kind = "incomplete"
                if i in decoded[side] and complete[other]:
                    kind = "no_equal_samples_reported" if entries[other] else "no_audio_stream_reported"
                require(finding["status"] == kind, "audio: inconsistent directional finding")


def validate(report):
    require(report["format"] == "uncopy.pair-analysis" and type(report["schema_version"]) is int and report["schema_version"] == 1, "unsupported report format/version")
    require(report["paths_may_be_lossy"] is False, "lossy path identity")
    sides = tuple(report[side]["path"] for side in ("left", "right"))
    require(all(isinstance(path, str) and path for path in sides) and sides[0] != sides[1], "invalid pair identity")
    for side in ("left", "right"):
        digest(report[side]["blake3"], side)
        integer(report[side]["size_bytes"], side)
    exact = report["exact"]
    if status(exact, {"not_requested", "reported_profile", "incomplete"}, "exact") != "not_requested":
        evidence = exact["evidence"]
        if status(evidence, {"no_group_reported", "identical_group", "incomplete"}, "exact.evidence") == "identical_group":
            index = integer(evidence["group_index"], "exact.group_index")
            require(index < len(exact["groups"]), "exact: dangling group")
            group = exact["groups"][index]
            require(set(sides) <= set(group["paths"]), "exact: wrong pair")
            require(report["left"]["blake3"] == report["right"]["blake3"] and report["left"]["size_bytes"] == report["right"]["size_bytes"] == evidence["size_bytes"] == group["size_bytes"], "exact: identity mismatch")
    for modality in ("visual", "acoustic"):
        records = direct_records(report[modality], sides, modality)
        for side in ("left", "right"):
            coverage(report["coverage"][side][modality], records, side, modality)
        scopes = {report["coverage"][side][modality]["scope"] for side in ("left", "right")}
        require("not_requested" not in scopes or len(scopes) == 1, modality + ": partial request")
        expected = next(k for k in ("incomplete", "scope_unknown", "reported_profile", "not_requested") if k in scopes)
        require(report[modality]["status"] == expected, modality + ": inconsistent scope")
        if modality == "acoustic":
            pcm_edges(report, records)
    spatial(report["spatial"])
    tracks(report)


def load(path):
    def pairs(items):
        result = {}
        for key, value in items:
            require(key not in result, "duplicate JSON key: " + key)
            result[key] = value
        return result

    def invalid_constant(value):
        raise InvalidReport("invalid JSON numeric constant: " + value)

    def finite(value):
        return number(float(value), "non-finite JSON number")

    return json.loads(Path(path).read_text(encoding="utf-8-sig"), object_pairs_hook=pairs,
                      parse_constant=invalid_constant, parse_float=finite)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("reports", nargs="+", type=Path)
    args = parser.parse_args()
    failed = False
    for path in args.reports:
        try:
            validate(load(path))
        except (OSError, ValueError, TypeError, KeyError, IndexError, OverflowError, RecursionError, AttributeError) as error:
            print(f"{path}: INVALID: {error}")
            failed = True
        else:
            print(f"{path}: valid pair report")
    return int(failed)


if __name__ == "__main__":
    raise SystemExit(main())
