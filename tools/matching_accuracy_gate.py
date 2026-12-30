"""Run generated opt-in accuracy controls against an explicit baseline executable.

The baseline must implement the saturation diagnostics preceding these candidates
(e.g. integration/backlog-20261227). This gate uses temporary synthetic media,
does not change defaults and does not need a private library.
"""
import argparse
import os
from pathlib import Path
import subprocess
import sys
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", required=True, type=Path)
    parser.add_argument("--reference", required=True, type=Path)
    args = parser.parse_args()
    candidate = args.uncopy.resolve(strict=True)
    reference = args.reference.resolve(strict=True)
    if os.path.samefile(candidate, reference):
        parser.error("pass separately built reference and candidate executables")

    tools_dir = Path(__file__).resolve().parent
    jobs = [
        ("native phase", ["sampling_phase_controls.py", candidate]),
        ("bounded phase library", ["phase_library_controls.py", candidate]),
        ("directional detail map", ["directional_detail_controls.py", "--uncopy", candidate]),
        ("subtitle packet review", ["-m", "unittest", "-v", "test_subtitle_packet_review"]),
        ("secondary audio anchors", ["secondary_anchor_controls.py", "--uncopy", candidate]),
        ("directional track retention", ["-m", "unittest", "-v", "test_pair_retention"]),
        ("full-thumbnail cold/warm parity and motion filtering", ["thumbnail_parity.py", "--candidate", candidate,
                                             "--reference", reference, "--allow-motion-filtering"]),
    ]
    with tempfile.TemporaryDirectory(prefix="uncopy-accuracy-") as work:
        jobs.append(("oriented crop and rate", ["compound_orientation_rate_controls.py",
                     "--uncopy", candidate, "--baseline", reference,
                     "--output", Path(work) / "compound"]))
        jobs.append(("crossed-modality parity", ["cross_modal_matrix.py",
                     "--root", Path(work) / "matrix", "--baseline", reference,
                     "--candidate", candidate]))
        env = dict(os.environ, UNCOPY_BIN=str(candidate))
        for label, command in jobs:
            print(f"Checking {label}", flush=True)
            subprocess.run([sys.executable, *command], cwd=tools_dir, env=env, check=True)
    print(f"All {len(jobs)} generated matching-accuracy gates passed.")


if __name__ == "__main__":
    main()
