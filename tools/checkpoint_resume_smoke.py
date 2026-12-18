#!/usr/bin/env python3
"""Check interrupted benchmark-suite resume using the real CLI and generated media."""
import argparse
from contextlib import redirect_stdout
from io import StringIO
from pathlib import Path
from tempfile import TemporaryDirectory
from unittest.mock import patch

import checkpoint_benchmark as benchmark
from evidence import read_json, require


class InterruptedPair(KeyboardInterrupt):
    """Simulate a stop after a successful cold scan, before its warm pass."""


def smoke(uncopy, output):
    args = ["--uncopy", str(uncopy), "--output-dir", str(output),
            "--generated", "--preset", "quick", "--seconds", "5"]
    measured = benchmark.measured
    calls = []

    def interrupted(exe, files, directory, seconds, batch, jobs, phase, *rest, **kwargs):
        if batch is not None and phase == "warm":
            raise InterruptedPair
        return measured(exe, files, directory, seconds, batch, jobs, phase, *rest, **kwargs)

    def counted(exe, files, directory, seconds, batch, jobs, phase, *rest, **kwargs):
        calls.append((batch, phase))
        return measured(exe, files, directory, seconds, batch, jobs, phase, *rest, **kwargs)

    with patch.object(benchmark, "measured", interrupted):
        try:
            benchmark.main(args)
        except InterruptedPair:
            pass
        else:
            raise RuntimeError("expected interruption before continuous warm pass")
    original, = output.glob("checkpoint-*")
    journal = read_json(original / "resume.json")
    require(len(journal["completed_profiles"]) == 1, "interrupted pair must not be reusable")

    with patch.object(benchmark, "measured", counted), redirect_stdout(StringIO()):
        require(benchmark.main([*args, "--resume", str(original)]) == 0, "resumed benchmark invalid")
    resumed, = set(output.glob("checkpoint-*")) - {original}
    summary = read_json(resumed / "summary.json")
    require(calls == [(4, "cold"), (4, "warm")], "resume must rerun the entire interrupted pair only")
    require(summary["valid"] and summary["resumed_passes"] == 2 and len(summary["rows"]) == 4,
            "resume must combine two reused and two fresh passes")
    require(all(row["evidence_equal"] and row["payload_equal"] for row in summary["rows"][1:]),
            "resumed benchmark changed evidence or fingerprint payloads")
    require(summary["rows"][-1]["decoder_processes"] == 0, "warm resume scanned media")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True, help="path to the release CLI")
    args = parser.parse_args()
    with TemporaryDirectory(prefix="uncopy-checkpoint-resume-") as work:
        smoke(args.uncopy.resolve(strict=True), Path(work).resolve())
    print("Checkpoint suite resume: two verified passes reused; interrupted pair reran with exact parity")


if __name__ == "__main__":
    main()
