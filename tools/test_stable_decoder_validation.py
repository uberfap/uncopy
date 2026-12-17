"""Frozen-release validation helper controls; no media tools or GPU needed."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from decoder_benchmark import fingerprint
import stable_decoder_validation as validation


class StableDecoderValidation(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.videos = [self.root / f"source-{i}.mp4" for i in range(8)]
        for i, path in enumerate(self.videos):
            path.write_bytes(bytes([i]) * 8)
        self.report = self.root / "cold.json"
        self.summary = self.root / "summary.json"
        self.report_data = {
            "videos": [{"path": str(path)} for path in self.videos],
            "decoder": {"software_only": [
                {"path": str(self.videos[2]), "reason": "unsupported_planar_metadata"}]},
        }
        self.summary_data = {
            "runs": [{"profile": "cuda-planar-mixed-stream", "jobs": 3,
                      "phase": "cold", "trial": 1, "build_role": "candidate",
                      "problems": [], "report": "cold.json"}],
            "provenance": {"inputs": [
                {"sha256": fingerprint(path), "bytes": path.stat().st_size}
                for path in self.videos]},
        }
        self.write_reports()

    def write_reports(self):
        self.report.write_text(json.dumps(self.report_data), encoding="utf-8")
        self.summary.write_text(json.dumps(self.summary_data), encoding="utf-8")

    def test_exact_input_selection(self):
        videos, eligible = validation.load_inputs(self.summary)
        self.assertEqual(videos, self.videos)
        self.assertEqual(eligible, [path for i, path in enumerate(videos) if i != 2])

    def test_same_size_content_change_rejected(self):
        self.videos[0].write_bytes(b"modified")
        with self.assertRaisesRegex(ValueError, "source bytes differ"):
            validation.load_inputs(self.summary)

    def test_failed_or_ambiguous_prior_run_rejected(self):
        self.summary_data["runs"][0]["problems"] = ["failure"]
        self.write_reports()
        with self.assertRaises(ValueError):
            validation.load_inputs(self.summary)
        self.summary_data["runs"][0]["problems"] = []
        self.summary_data["runs"].append(self.summary_data["runs"][0])
        self.write_reports()
        with self.assertRaises(ValueError):
            validation.load_inputs(self.summary)

    def test_unknown_exclusion_rejected(self):
        self.report_data["decoder"]["software_only"][0]["path"] = "missing"
        self.write_reports()
        with self.assertRaises(ValueError):
            validation.load_inputs(self.summary)

    def test_both_matrices_run_even_after_failure(self):
        exe = self.root / "uncopy"
        exe.write_bytes(b"candidate")
        videos, eligible = validation.load_inputs(self.summary)
        with patch.object(validation.subprocess, "run") as run:
            run.side_effect = [
                unittest.mock.Mock(returncode=1),
                unittest.mock.Mock(returncode=0),
            ]
            self.assertEqual(validation.run_validation(exe, self.root / "out",
                                                       videos, eligible), 1)
        self.assertEqual(run.call_count, 2)
        first, second = [call.args[0] for call in run.call_args_list]
        self.assertEqual(first[first.index("--") + 1:], list(map(str, videos)))
        self.assertEqual(second[second.index("--") + 1:], list(map(str, eligible)))
        for command in (first, second):
            self.assertIn("--require-exact-payloads", command)
            self.assertIn("--allow-cuda-recovery-diagnostic", command)
            self.assertIn("--warm", command)


if __name__ == "__main__":
    unittest.main()
