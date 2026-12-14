"""Duration audit controls; no real media or FFmpeg needed."""
import contextlib
import gzip
import io
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import audit_durations as audit


class DurationAudit(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.report = {
            "schema_version": 1, "visual_evidence_only": True, "uncopy_version": "fixture",
            "videos": [{"path": "short.mp4", "duration_seconds": 9.5},
                       {"path": "long.mp4", "duration_seconds": 1799.5}],
        }
        self.path = self.root / "report.json"
        self.path.write_text(json.dumps(self.report), encoding="utf-8")

    def test_plain_and_gzip_keep_exact_durations_and_sort_order(self):
        archive = self.root / "report.gz"
        archive.write_bytes(gzip.compress(self.path.read_bytes()))
        for path in (self.path, archive):
            self.assertEqual(audit.ranked_videos(audit.read_report(path)),
                             [("long.mp4", 1799.5), ("short.mp4", 9.5)])
        self.assertEqual(audit.clock(1799.5), "29:59.50")
        self.assertEqual(audit.clock(1800), "30:00.00")
        self.assertEqual(audit.clock(3600), "60:00.00")

    def test_invalid_or_duplicate_records_are_rejected(self):
        for value in (0, -1, True, float("nan"), "10"):
            self.report["videos"][0]["duration_seconds"] = value
            with self.assertRaises(ValueError):
                audit.ranked_videos(self.report)
        self.report["videos"][0]["duration_seconds"] = 1
        self.report["videos"][0]["path"] = "long.mp4"
        with self.assertRaises(ValueError):
            audit.ranked_videos(self.report)

    def test_report_paths_are_never_probed_implicitly(self):
        output = io.StringIO()
        with patch.object(audit, "probe") as probe, contextlib.redirect_stdout(output):
            self.assertEqual(audit.main([str(self.path)]), 0)
            probe.assert_not_called()
        self.assertIn("29:59.50", output.getvalue())

    def test_manual_pair_compares_container_duration(self):
        source = self.root / "chosen.mp4"
        source.touch()
        output = io.StringIO()
        with patch.object(audit, "probe", return_value={"format": {"duration": "1799"}}) as probe:
            with contextlib.redirect_stdout(output):
                self.assertEqual(audit.main([str(self.path), "--media", str(source)]), 0)
            probe.assert_called_once_with(source)
        self.assertIn("+0.500000 seconds", output.getvalue())
        self.assertIn("Identity is not independently verified", output.getvalue())
