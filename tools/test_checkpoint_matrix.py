"""Exercise the integrated checkpoint matrix without media subprocesses."""
import copy
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from checkpoint_matrix import aggregate, pass_order, profiles, run_matrix


def report():
    return dict(schema_version=1, uncopy_version="test", visual_evidence_only=True,
                sampling_hz=8, videos=[{"path": "a"}, {"path": "b"}],
                partial_videos=[], timeline_recovered=[], issues=[],
                matches=[{"left": "a", "right": "b"}], suppressed_lookups=0,
                suppressed_rate_groups=0,
                metrics={"matching": [{"sampling_hz": 8, "index_seconds": 1,
                                       "query_seconds": 2, "query_samples": 10,
                                       "rgb_comparisons": 20, "offset_candidates": 2,
                                       "suppressed_lookups": 0}]})


def measure(exe, files, directory, seconds, batch, jobs, phase, continuous, progress, threads):
    cold = phase == "cold"
    row = dict(batch=batch, continuous=continuous, phase=phase, exit_code=0,
               problems=[], requested_decoder_threads=threads, matches=1,
               fingerprint_payload_sha256=["a" * 64, "b" * 64], wall_seconds=8 / threads if cold else 0.1,
               decode_seconds=6 / threads if cold else 0, grid_spool_bytes=100 if cold else 0,
               decoder_processes=2 if cold else 0, decoded_samples=192 if cold else 0,
               checkpoint={"source_bytes_hashed": 1000, "verification_batches": 2} if batch else None)
    return row, report()


class MatrixTests(unittest.TestCase):
    def setUp(self):
        patcher = patch("checkpoint_matrix.media_tool_hashes",
                        return_value={"ffmpeg": "a" * 64, "ffprobe": "b" * 64})
        self.media_hashes = patcher.start()
        self.addCleanup(patcher.stop)

    def test_profile_order_keeps_reference_first(self):
        matrix = profiles(Path("candidate"), 4, 4, Path("reference"))
        self.assertEqual(len(matrix), 6)
        self.assertEqual(matrix[0][0], "reference-ordinary-t1")
        self.assertEqual(pass_order(matrix, 1), matrix)
        self.assertEqual(pass_order(matrix, 2), matrix[:1] + matrix[:0:-1])
        self.assertEqual(len(profiles(Path("candidate"), 4, 4)), 4)
        for threads, batch in ((1, 4), (9, 4), (4, 0), (4, 9)):
            with self.assertRaises(ValueError):
                profiles(Path("candidate"), threads, batch)

    def fixture(self, root):
        exe, other, a, b = [root / name for name in ("exe", "ref", "a.mp4", "b.mp4")]
        for path in (exe, other, a, b):
            path.write_bytes(path.name.encode())
        return exe, other, [a, b]

    @patch("checkpoint_matrix.tool_version", return_value="fixture")
    def test_full_matrix_uses_shared_inputs_and_exact_payloads(self, _):
        for with_reference in (False, True):
            with self.subTest(reference=with_reference), tempfile.TemporaryDirectory() as work:
                root = Path(work)
                exe, reference, files = self.fixture(root)
                matrix = profiles(exe, 4, 4, reference if with_reference else None)
                result = run_matrix(root, files, matrix, 5, 2, 2, True, False, measure)
                self.assertTrue(result["valid"])
                self.assertEqual(len(result["rows"]), 4 * len(matrix))
                self.assertEqual(result["status"], "complete")
                self.assertTrue(all(r["payload_equal"] for r in result["rows"][1:]))
                self.assertEqual(result["aggregates"][-1]["observed_speedup_vs_reference_ordinary"], 4)
                self.assertEqual(result["aggregates"][-1]["observed_overhead_vs_same_thread_ordinary"], 1)
                self.assertEqual(json.loads((root / "summary.json").read_text()), result)
                self.assertIsNone(aggregate(result["rows"][:-1], matrix, 2))
                self.assertIsNone(aggregate(result["rows"] + [result["rows"][0]], matrix, 2))

    @patch("checkpoint_matrix.tool_version", return_value="fixture")
    def test_failed_parity_stops_before_more_decoding(self, _):
        for fault in ("payload", "evidence", "threads", "warm", "missing-payload"):
            with self.subTest(fault=fault), tempfile.TemporaryDirectory() as work:
                root = Path(work)
                exe, _, files = self.fixture(root)
                calls = []
                def broken(*args):
                    calls.append(args)
                    row, evidence = measure(*args)
                    if len(calls) == 2:
                        if fault == "payload":
                            row["fingerprint_payload_sha256"] = ["b" * 64]
                        elif fault == "evidence":
                            evidence["matches"][0]["offset_seconds"] = 1
                        elif fault == "threads":
                            row["requested_decoder_threads"] = 8
                        elif fault == "missing-payload":
                            row["fingerprint_payload_sha256"] = ["a" * 64]
                        else:
                            row["decoder_processes"] = 1
                    return row, evidence
                result = run_matrix(root, files, profiles(exe, 4, 4), 5, 2, 1,
                                    True, False, broken)
                self.assertFalse(result["valid"])
                self.assertEqual(result["status"], "failed")
                self.assertEqual(len(calls), 2)
                self.assertTrue(result["rows"][-1]["problems"])
                self.assertNotIn("aggregates", result)

    @patch("checkpoint_matrix.tool_version", return_value="fixture")
    def test_media_tool_change_rejects_complete_looking_pass(self, _):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            exe, _, files = self.fixture(root)
            hashes = self.media_hashes.return_value
            def changed(*args):
                self.media_hashes.return_value = dict(hashes, ffprobe="c" * 64)
                return measure(*args)
            result = run_matrix(root, files, profiles(exe, 4, 4), 5, 2, 1,
                                True, False, changed)
            self.assertFalse(result["valid"])
            self.assertEqual(result["status"], "failed")
            self.assertIn("FFmpeg or ffprobe binary changed", result["error"])
            self.assertNotIn("aggregates", result)
            self.assertEqual(result["tool_sha256"], hashes)

    @patch("checkpoint_matrix.tool_version", return_value="fixture")
    def test_source_change_and_interrupt_do_not_publish_valid_result(self, _):
        for interrupt in (False, True):
            with self.subTest(interrupt=interrupt), tempfile.TemporaryDirectory() as work:
                root = Path(work)
                exe, _, files = self.fixture(root)
                def broken(*args):
                    if interrupt:
                        raise KeyboardInterrupt
                    files[0].write_bytes(b"modified")
                    return measure(*args)
                result = run_matrix(root, files, profiles(exe, 4, 4), 5, 2, 1,
                                    True, False, broken)
                self.assertFalse(result["valid"])
                self.assertEqual(result["status"], "interrupted" if interrupt else "failed")
                self.assertNotIn("aggregates", result)


if __name__ == "__main__":
    unittest.main()
