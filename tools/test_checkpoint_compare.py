"""Cross-build benchmark comparison rejects incomplete or incomparable suites."""
import copy
import json
from pathlib import Path
import tempfile
import unittest

from checkpoint_compare import checked_rows, compare_suites


def fixture(root, executable, generated=False):
    root.mkdir()
    summary = dict(schema_version=1, valid=True, status="complete", repeats=1,
                   inputs=[dict(sha256="a" * 64, bytes=20), dict(sha256="b" * 64, bytes=30)],
                   executable_sha256=executable, platform="test", ffmpeg="test", ffprobe="test",
                   tool_sha256={"ffmpeg": "a" * 64, "ffprobe": "b" * 64},
                   seconds=5, jobs=2, generated=generated, rows=[], planned_passes=4)
    for batch, continuous in [(None, False), (4, True)]:
        directory = root / f"trial-1-batch-{batch}-continuous-{int(continuous)}"
        directory.mkdir()
        for phase in ("cold", "warm"):
            row = dict(trial=1, batch=batch, continuous=continuous, phase=phase,
                       exit_code=0, problems=[], matches=1, evidence_equal=True, payload_equal=True,
                       fingerprint_payload_sha256=["c" * 64, "d" * 64],
                       wall_seconds=2 if phase == "cold" else 0.1,
                       decode_seconds=1 if phase == "cold" else 0,
                       grid_spool_bytes=123 if phase == "cold" else 0,
                       decoder_processes=2 if phase == "cold" else 0,
                       decoded_samples=20 if phase == "cold" else 0)
            paths = [str(root / name) if generated else name for name in ("source.mp4", "padded.mp4")]
            report = dict(schema_version=1, uncopy_version="test", visual_evidence_only=True,
                          sampling_hz=4, videos=[{"path": p} for p in paths], partial_videos=[],
                          timeline_recovered=[], issues=[], matches=[dict(left=paths[0], right=paths[1])],
                          suppressed_lookups=0, suppressed_rate_groups=0,
                          metrics={"discovered_files": 2, "decoder_processes": row["decoder_processes"],
                                   "decoded_samples": row["decoded_samples"], "grid_spool_bytes": row["grid_spool_bytes"],
                                   "matching": [{"sampling_hz": 4, "index_seconds": 1,
                                                "query_seconds": 2, "query_samples": 10,
                                                "rgb_comparisons": 20, "offset_candidates": 2,
                                                "suppressed_lookups": 0}]})
            (directory / (phase + ".json")).write_text(json.dumps(report), encoding="utf-8")
            summary["rows"].append(row)
    path = root / "summary.json"
    path.write_text(json.dumps(summary), encoding="utf-8")
    return path, summary


class CheckpointCompareTests(unittest.TestCase):
    def test_complete_real_and_generated_suites(self):
        for generated in (False, True):
            with self.subTest(generated=generated), tempfile.TemporaryDirectory() as work:
                root = Path(work)
                a, _ = fixture(root / "before", "1" * 64, generated)
                b, _ = fixture(root / "after", "2" * 64, generated)
                result = compare_suites(a, b)
                self.assertTrue(result["valid"])
                self.assertEqual(result["passes"], 4)
                self.assertEqual(len(result["profiles"]), 2)
                self.assertEqual(result["profiles"][1]["observed_speedup"], 1)

    def test_incomplete_duplicate_and_failed_passes_are_rejected(self):
        with tempfile.TemporaryDirectory() as work:
            _, summary = fixture(Path(work) / "fixture", "1" * 64)
            for change in ("missing", "duplicate", "running", "failed", "parity"):
                with self.subTest(change=change):
                    bad = copy.deepcopy(summary)
                    if change == "missing":
                        bad["rows"].pop()
                    elif change == "duplicate":
                        bad["rows"].append(bad["rows"][0])
                    elif change == "running":
                        bad["status"] = "running"
                    elif change == "failed":
                        bad["rows"][0]["problems"] = ["decode failed"]
                    else:
                        bad["rows"][1]["evidence_equal"] = False
                    with self.assertRaises(ValueError):
                        checked_rows(bad)

    def test_mismatch_refuses_timing_and_input_changes_refuse_comparison(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a, _ = fixture(root / "before", "1" * 64)
            b, summary = fixture(root / "after", "2" * 64)
            summary["rows"][2]["fingerprint_payload_sha256"][0] = "e" * 64
            b.write_text(json.dumps(summary), encoding="utf-8")
            result = compare_suites(a, b)
            self.assertFalse(result["valid"])
            self.assertNotIn("profiles", result)
            self.assertFalse(result["mismatches"][0]["payload_equal"])
            summary["inputs"][0]["bytes"] += 1
            b.write_text(json.dumps(summary), encoding="utf-8")
            with self.assertRaises(ValueError):
                compare_suites(a, b)

    def test_changed_evidence_with_equal_payloads_fails(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a, _ = fixture(root / "before", "1" * 64)
            b, _ = fixture(root / "after", "2" * 64)
            report = b.parent / "trial-1-batch-4-continuous-1" / "cold.json"
            changed = json.loads(report.read_text(encoding="utf-8"))
            changed["matches"][0]["offset_seconds"] = 1
            report.write_text(json.dumps(changed), encoding="utf-8")
            result = compare_suites(a, b)
            self.assertFalse(result["valid"])
            self.assertTrue(result["mismatches"][0]["payload_equal"])
            self.assertFalse(result["mismatches"][0]["evidence_equal"])

    def test_mismatched_thread_budgets_are_incomparable(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a, _ = fixture(root / "before", "1" * 64)
            b, summary = fixture(root / "after", "2" * 64)
            summary["decoder_threads"] = 4
            for row in summary["rows"]:
                row["requested_decoder_threads"] = 4
            b.write_text(json.dumps(summary), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "decoder_threads"):
                compare_suites(a, b)
            summary["rows"][0]["requested_decoder_threads"] = 2
            with self.assertRaisesRegex(ValueError, "thread setting"):
                checked_rows(summary)

    def test_equal_but_incomplete_suites_are_not_valid(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a, sa = fixture(root / "before", "1" * 64)
            b, sb = fixture(root / "after", "2" * 64)
            for change in ("payload", "cold", "warm", "counter", "unpinned", "tool_mismatch"):
                with self.subTest(change=change):
                    old, new = copy.deepcopy(sa), copy.deepcopy(sb)
                    for row in (old, new):
                        if change == "payload":
                            row["rows"][0]["fingerprint_payload_sha256"].pop()
                        elif change == "cold":
                            row["rows"][0]["decoder_processes"] = 0
                        elif change == "warm":
                            row["rows"][1]["grid_spool_bytes"] = 1
                        elif change == "counter":
                            row["rows"][0]["decoded_samples"] = True
                        elif change == "unpinned":
                            row["tool_sha256"]["ffmpeg"] = "broken"
                    if change == "tool_mismatch":
                        new["tool_sha256"]["ffmpeg"] = "c" * 64
                    a.write_text(json.dumps(old), encoding="utf-8")
                    b.write_text(json.dumps(new), encoding="utf-8")
                    with self.assertRaises((ValueError, KeyError)):
                        compare_suites(a, b)

    def test_agreeing_changed_reports_and_payloads_still_fail_within_suite(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a, sa = fixture(root / "before", "1" * 64)
            b, sb = fixture(root / "after", "2" * 64)
            for path, data in ((a, sa), (b, sb)):
                data["rows"][2]["fingerprint_payload_sha256"][0] = "e" * 64
                path.write_text(json.dumps(data), encoding="utf-8")
                report_path = path.parent / "trial-1-batch-4-continuous-1" / "cold.json"
                report = json.loads(report_path.read_text(encoding="utf-8"))
                report["matches"][0]["offset_seconds"] = 3
                report_path.write_text(json.dumps(report), encoding="utf-8")
            result = compare_suites(a, b)
            self.assertFalse(result["valid"])
            self.assertNotIn("profiles", result)
            self.assertEqual({row["scope"] for row in result["mismatches"]},
                             {"before_within_suite", "after_within_suite"})

    def test_report_and_summary_counter_disagreement_refuses_timing(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            a, _ = fixture(root / "before", "1" * 64)
            b, _ = fixture(root / "after", "2" * 64)
            report_path = b.parent / "trial-1-batch-4-continuous-1" / "cold.json"
            report = json.loads(report_path.read_text(encoding="utf-8"))
            report["metrics"]["decoder_processes"] = 99
            report_path.write_text(json.dumps(report), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "decode counters"):
                compare_suites(a, b)
