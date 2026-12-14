"""Compare telemetry overhead on one generated fixture, never a private library."""
import argparse
import json
from pathlib import Path
from statistics import median
import tempfile
import time

from decoder_benchmark import check_run, fingerprint, run
from decoder_fixtures import generated_files
from evidence import compare


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--output", required=True, type=Path)
    parser.add_argument("--repeat", type=int, default=2)
    args = parser.parse_args(argv)
    if not 1 <= args.repeat <= 5:
        parser.error("repeat must be 1..5")
    exe = args.uncopy.resolve(strict=True)
    if args.output.exists():
        parser.error("refusing to overwrite output")
    rows = []
    baseline = None
    with tempfile.TemporaryDirectory(prefix="uncopy-telemetry-") as work:
        root = Path(work)
        files = generated_files(root / "media")
        expected = [fingerprint(p) for p in [exe, *files]]
        for trial in range(args.repeat):
            # Alternate order to reduce systematic OS-cache and thermal bias.
            order = (False, True) if trial % 2 == 0 else (True, False)
            for resources in order:
                directory = root / f"r{trial}-{int(resources)}"
                directory.mkdir()
                start = time.monotonic()
                row, report = run(exe, files, directory, "software", 2, "cold",
                                  resources=resources)
                full_seconds = time.monotonic() - start
                usable = check_run(row, report, files)
                equal = False
                if usable:
                    if baseline is None:
                        baseline = report
                    equal = compare(baseline, report)["evidence_equal"]
                # Only generated fixtures; export summary counters, not paths.
                rows.append(dict(trial=trial + 1, resources_enabled=resources,
                                 child_wall_seconds=row["wall_seconds"],
                                 full_pass_seconds=full_seconds,
                                 decode_seconds=row.get("decode_seconds"),
                                 exit_code=row["exit_code"], evidence_equal=equal,
                                 valid=usable and equal, resources=row.get("resources")))
        if [fingerprint(p) for p in [exe, *files]] != expected:
            raise RuntimeError("executable or generated inputs changed")
    result = {"schema_version": 1, "generated_only": True, "workers": 2,
              "profile": "software", "executable_sha256": expected[0],
              "runs": rows, "all_valid": all(r["valid"] for r in rows)}
    if result["all_valid"]:
        for field in ("child_wall_seconds", "full_pass_seconds"):
            plain = median(r[field] for r in rows if not r["resources_enabled"])
            observed = median(r[field] for r in rows if r["resources_enabled"])
            result[field + "_monitored_over_plain"] = observed / plain if plain > 0 else None
    with args.output.open("x", encoding="utf-8") as output:
        json.dump(result, output, indent=2, allow_nan=False)
        output.write("\n")
    print(f"Telemetry controls: {len(rows)} runs, all valid={result['all_valid']}")
    return int(not result["all_valid"])


if __name__ == "__main__":
    raise SystemExit(main())
