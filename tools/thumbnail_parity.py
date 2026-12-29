#!/usr/bin/env python3
"""Compare cold/warm visual evidence and fingerprint bytes on generated videos."""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import tempfile
import time

from decoder_fixtures import generated_files, localization
from evidence import compare


def verify(condition, message):
    if not condition:
        raise ValueError(message)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--reference", type=Path, required=True)
    parser.add_argument("--candidate", type=Path, required=True)
    args = parser.parse_args()
    binaries = {"reference": args.reference.resolve(strict=True),
                "candidate": args.candidate.resolve(strict=True)}
    with tempfile.TemporaryDirectory(prefix="uncopy-thumbnail-parity-") as work:
        root = Path(work)
        media = generated_files(root / "media")
        runs = []
        first = None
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
                    parity = compare(first, report)
                    verify(parity["evidence_equal"] and not parity["diagnostic_changes"]
                           and not parity["invariant_counter_changes"], "evidence or counters changed")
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
        verify(compare(first, repaired)["evidence_equal"], "repair changed evidence")
        verify({p.name: hashlib.sha256(p.read_bytes()).hexdigest() for p in cache.glob("*.ucfp")}
               == original_payloads, "damaged payload was not restored")
        print(json.dumps(dict(runs=runs, localization=localization(first),
                              identical_payloads=len(original_payloads),
                              corruption_repair_samples=repaired["metrics"]["decoded_samples"]),
                         indent=2))


if __name__ == "__main__":
    main()
