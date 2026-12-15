"""Checkpoint measurement contract without running media subprocesses."""
import copy
import tempfile
from pathlib import Path
import unittest

from checkpoint_benchmark import (candidate_profiles, eligible_metadata, estimate_remaining, main,
                                  payloads, validate_checkpoint)


class CheckpointBenchmarkTests(unittest.TestCase):
    def test_exact_cfr_metadata_prefilter(self):
        fixture = {"streams": [{
            "codec_name": "h264", "r_frame_rate": "30000/1001",
            "avg_frame_rate": "30000/1001", "time_base": "1/30000",
            "start_time": "0.000000", "duration_ts": 3003000,
            "duration": "100.100000", "nb_frames": "3000"}],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2",
                       "start_time": "0.000000", "duration": "100.100000"}}
        self.assertTrue(eligible_metadata(fixture, 65, 180, 60))
        self.assertFalse(eligible_metadata(fixture, 65, 180, 120))
        for field, value in (("codec_name", "hevc"), ("avg_frame_rate", "30/1"),
                             ("time_base", "1/1000"), ("duration_ts", 3003001),
                             ("nb_frames", "2999"), ("start_time", "0.100"),
                             ("duration", "100.101"), ("side_data_list", [])):
            with self.subTest(field=field):
                bad = copy.deepcopy(fixture)
                bad["streams"][0][field] = value
                self.assertFalse(eligible_metadata(bad, 65, 180, 60))
        for field, value in (("duration", "100.103"), ("start_time", "0.001"),
                             ("format_name", "matroska,webm")):
            with self.subTest(field=field):
                bad = copy.deepcopy(fixture)
                bad["format"][field] = value
                self.assertFalse(eligible_metadata(bad, 65, 180, 60))
        bad = copy.deepcopy(fixture)
        bad["streams"].append(copy.deepcopy(bad["streams"][0]))
        self.assertFalse(eligible_metadata(bad, 65, 180, 60))

    def test_matrix_selection(self):
        self.assertEqual(candidate_profiles(), [(1, False), (4, False)])
        self.assertEqual(candidate_profiles(continuous=True),
                         [(1, False), (4, False), (1, True), (4, True)])
        self.assertEqual(candidate_profiles(preset="quick"), [(4, True)])
        self.assertEqual(candidate_profiles(preset="standard"), [(4, False), (4, True)])
        self.assertEqual(candidate_profiles(preset="exhaustive"),
                         candidate_profiles(continuous=True))
        self.assertEqual(candidate_profiles(profiles=["continuous:8", "segmented:2"]),
                         [(8, True), (2, False)])
        for kwargs in ({"batch": [4]}, {"batch": [1, 1]}, {"batch": [1, 9]},
                       {"profiles": ["ordinary"]}, {"profiles": ["continuous:0"]},
                       {"profiles": ["continuous:4", "continuous:4"]},
                       {"preset": "quick", "continuous": True},
                       {"preset": "quick", "batch": [1, 4]},
                       {"preset": "quick", "profiles": ["continuous:4"]}):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                candidate_profiles(**kwargs)

    def test_invalid_profiles_do_not_create_output(self):
        with tempfile.TemporaryDirectory() as work:
            output = Path(work) / "output"
            with self.assertRaises(SystemExit) as error:
                main(["--uncopy", str(Path(work) / "absent"), "--output-dir", str(output),
                      "--generated", "--profiles", "invalid"])
            self.assertEqual(error.exception.code, 2)
            self.assertFalse(output.exists())

    def test_invalid_thread_budget_does_not_create_output(self):
        with tempfile.TemporaryDirectory() as work:
            output = Path(work) / "output"
            for threads in ("0", "9"):
                with self.subTest(threads=threads), self.assertRaises(SystemExit) as error:
                    main(["--uncopy", str(Path(work) / "absent"),
                          "--output-dir", str(output), "--generated",
                          "--decoder-threads", threads])
                self.assertEqual(error.exception.code, 2)
                self.assertFalse(output.exists())

    def test_eta_separates_cold_and_warm_and_uses_profile_costs(self):
        candidates = [(4, True)]
        def row(batch, continuous, phase, seconds, problems=None):
            return dict(batch=batch, continuous=continuous, phase=phase,
                        pass_seconds=seconds, problems=problems or [])
        rows = [row(None, False, "cold", 100)]
        self.assertIsNone(estimate_remaining(rows, candidates, 2))
        rows.append(row(None, False, "warm", 2))
        self.assertEqual(estimate_remaining(rows, candidates, 2), 306)
        rows.extend([row(4, True, "cold", 150), row(4, True, "warm", 3)])
        self.assertEqual(estimate_remaining(rows, candidates, 2), 255)
        rows.extend([row(None, False, "cold", 100), row(None, False, "warm", 2)])
        self.assertEqual(estimate_remaining(rows, candidates, 2), 153)
        rows.extend([row(4, True, "cold", 900, ["failure"]), row(4, True, "warm", 3)])
        self.assertEqual(estimate_remaining(rows, candidates, 2), 0)

    def test_batch_and_storage_counters(self):
        row = dict(hits=0, decodes=8, writes=8, bytes_written=100, unpacked_bytes=200,
                   verification_batches=2, source_hashes=5, source_bytes_hashed=500)
        self.assertEqual(validate_checkpoint(row, 4, "cold"), [])
        self.assertEqual(validate_checkpoint({**row, "replay_bytes": 100}, 4, "cold"), [])
        for bad in [True, -1, 101, None]:
            self.assertTrue(validate_checkpoint({**row, "replay_bytes": bad}, 4, "cold"))
        self.assertTrue(validate_checkpoint(row, 1, "cold"))
        self.assertTrue(validate_checkpoint({**row, "verification_batches": 1}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "bytes_written": 201}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "writes": 7}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "hits": 1}, 4, "cold"))
        self.assertTrue(validate_checkpoint(row, 4, "warm"))
        warm = {k: 0 for k in row}
        self.assertEqual(validate_checkpoint(warm, 4, "warm"), [])
        self.assertTrue(validate_checkpoint({**warm, "decodes": True}, 4, "warm"))

    def test_exact_payload_digest_ignores_only_key_and_checksum(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            path = root / "a.ucfp"
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"payload" + bytes(32))
            first = payloads(root)
            path.write_bytes(b"UNCPFP01" + b"x" * 32 + b"payload" + b"y" * 32)
            self.assertEqual(first, payloads(root))
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"changed" + bytes(32))
            self.assertNotEqual(first, payloads(root))
            path.write_bytes(b"UNCPFP01")
            with self.assertRaises(ValueError):
                payloads(root)
