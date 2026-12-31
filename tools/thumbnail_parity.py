#!/usr/bin/env python3
"""Compare cold/warm visual evidence and fingerprint bytes on generated videos."""
import argparse
from collections import Counter
from statistics import median
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time

from decoder_fixtures import generated_files, localization
from evidence import canonical, compare


def verify(condition, message):
    if not condition:
        raise ValueError(message)


def measured_record(match):
    # Ambiguity and review ordering are derived from retained alternatives.
    # Geometry, sampled positions, RGB/motion evidence and alignment identity
    # remain measured evidence and are not removed from this comparison.
    return canonical({k: v for k, v in match.items() if k not in ("review", "ambiguous")})


def planted_records(report):
    expected = {"turn": 11.375, "padded": 0.0}
    found = Counter()
    for match in report["matches"]:
        left, right = (Path(match[key]).stem for key in ("left", "right"))
        query = right if left == "source" else left if right == "source" else None
        if query not in expected:
            continue
        points = match["aligned_positions"]
        if not points or points[-1][0] - points[0][0] < 3:
            continue
        offsets = [a-b if left == "source" else b-a for a,b in points]
        if abs(median(offsets)-expected[query]) <= .25:
            found[measured_record(match)] += 1
    return found


def existing_neighborhood(candidate, before):
    keys = ("left", "right", "transform", "spatial_match", "left_region", "right_region", "rate")
    for prior in before:
        if any(prior.get(k) != candidate.get(k) for k in keys):
            continue
        if abs(prior["offset_seconds"]-candidate["offset_seconds"]) > .25:
            continue
        if all(min(prior[f"{s}_interval"]["end_seconds"], candidate[f"{s}_interval"]["end_seconds"])
               > max(prior[f"{s}_interval"]["start_seconds"], candidate[f"{s}_interval"]["start_seconds"])
               for s in ("left", "right")):
            return True
    return False


def verify_motion_filtering(reference, candidate):
    """Explicit allowance for stricter motion verification on this fixture.

    This is not a generic parity bypass: retrieval/fingerprint invariants,
    exact planted measured records, unrelated negatives and prior alignment
    neighborhoods must remain intact. Within each binary all cold/warm runs
    still require strict parity. Only legacy off-target alternatives may
    disappear or be reselected by ordinary consolidation.
    """
    parity = compare(reference, candidate)
    verify(not parity["diagnostic_changes"] and not parity["invariant_counter_changes"],
           "diagnostics or retrieval counters changed")
    verify(not set(parity["evidence_changes"]) - {"matches", "withheld_fine_motion_runs",
                                                "multiscale_motion_rescues"},
           "evidence other than visual alignment records changed")
    before, after = localization(reference), localization(candidate)
    verify(not before["missed"] and not after["missed"] and not after["static_negative_records"],
           "planted localization or unrelated negative changed")
    verify(planted_records(reference) == planted_records(candidate),
           "measured planted alignment changed")
    verify(after["off_target_records"] <= before["off_target_records"],
           "more off-target alternatives than reference")
    if not parity["evidence_equal"]:
        verify("matches" in parity["evidence_changes"], "motion telemetry changed without measured record change")
        verify(candidate.get("withheld_fine_motion_runs", 0) > 0,
               "changed matching without withheld-motion diagnostics")
        verify(after["off_target_records"] < before["off_target_records"],
               "matching changed but off-target alternatives did not decrease")
        previous = set(map(measured_record, reference["matches"]))
        verify(all(measured_record(m) in previous or existing_neighborhood(m, reference["matches"])
                   for m in candidate["matches"]),
               "new visual alignment outside previously measured neighborhood")
    return {"reference_localization": before, "candidate_localization": after,
            "withheld_fine_motion_runs": candidate.get("withheld_fine_motion_runs", 0)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    parser.add_argument("--allow-motion-filtering", action="store_true",
                        help="Allow explicit off-target signed-motion withholding while requiring exact planted evidence and fingerprint parity")
    args = parser.parse_args()
    binaries = {"reference": args.reference.resolve(strict=True),
                "candidate": args.candidate.resolve(strict=True)}
    with tempfile.TemporaryDirectory(prefix="uncopy-thumbnail-parity-") as work:
        root = Path(work)
        media = generated_files(root / "media")
        runs = []
        first = None
        first_by_binary = {}
        motion_comparison = None
        original_payloads = None
        for trial in range(2):
            for name in (("reference", "candidate") if trial == 0 else ("candidate", "reference")):
                cache = root / f"{name}-{trial}"
                for mode in ("cold", "warm"):
                    output = root / f"{name}-{trial}-{mode}.json"
                    start = time.monotonic()
                    subprocess.run([binaries[name], "find-excerpts", "--sampling", "dense",
                                    "--jobs", "1", "--cache-dir", cache, "--json-report", output,
                                    *media], check=True, stdout=subprocess.DEVNULL, timeout=300)
                    wall = time.monotonic() - start
                    report = json.loads(output.read_text(encoding="utf-8-sig"))
                    metrics = report["metrics"]
                    if first is None:
                        first = report
                    if name not in first_by_binary:
                        first_by_binary[name] = report
                    expected = first_by_binary[name] if args.allow_motion_filtering else first
                    parity = compare(expected, report)
                    verify(parity["evidence_equal"] and not parity["diagnostic_changes"]
                           and not parity["invariant_counter_changes"], "evidence or counters changed")
                    if args.allow_motion_filtering and len(first_by_binary) == 2:
                        motion_comparison = verify_motion_filtering(first_by_binary["reference"],
                                                                   first_by_binary["candidate"])
                    verify(not report["issues"] and not report["partial_videos"], "incomplete scan")
                    truth = localization(report)
                    verify(not truth["missed"] and not truth["static_negative_records"],
                           "ground truth failed")
                    verify((metrics["decoded_samples"] > 0) == (mode == 'cold'),
                           "unexpected decode work")
                    payloads = {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
                                for p in cache.glob("*.ucfp")}
                    verify(len(payloads) == len(media), "expected four complete payloads")
                    if original_payloads is None:
                        original_payloads = payloads
                    verify(original_payloads == payloads, "fingerprint file changed")
                    runs.append(dict(binary=name, trial=trial, mode=mode,
                                     elapsed_seconds=wall, matches=len(report["matches"]),
                                     decoded_samples=metrics["decoded_samples"],
                                     fingerprint_worker_seconds=metrics["fingerprint_worker_seconds"]))
        # Fault injection is restricted to this temporary generated cache.
        # The candidate must reject and regenerate the bad payload, not pass
        # merely because baseline and candidate accepted the same wrong bytes.
        cache = root / "candidate-1"
        damaged = next(iter(sorted(cache.glob("*.ucfp"))))
        with damaged.open("r+b") as file:
            file.seek(-1, 2)
            tail = file.read(1)
            file.seek(-1, 2)
            file.write(bytes([tail[0] ^ 1]))
        output = root / "repaired.json"
        subprocess.run([binaries["candidate"], "find-excerpts", "--sampling", "dense",
                        "--jobs", "1", "--cache-dir", cache, "--json-report", output, *media],
                       check=True, stdout=subprocess.DEVNULL, timeout=300)
        repaired = json.loads(output.read_text(encoding="utf-8-sig"))
        verify(repaired["metrics"]["decoded_samples"] > 0, "corruption did not trigger decoding")
        verify(compare(first_by_binary["candidate"], repaired)["evidence_equal"],
               "repair changed evidence")
        verify({p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in cache.glob("*.ucfp")}
               == original_payloads, "damaged payload was not restored")
        print(json.dumps(dict(runs=runs, localization=localization(first_by_binary["candidate"]),
                              motion_filtering=motion_comparison,
                              identical_payloads=len(original_payloads),
                              corruption_repair_samples=repaired["metrics"]["decoded_samples"]),
                         indent=2))


if __name__ == "__main__":
    main()
