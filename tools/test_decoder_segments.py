"""Segment boundaries and checkpoint validation, without FFmpeg."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from decoder_segments import (checkpoint_path, digest, load_checkpoint,
                              publish_checkpoint, resume, validate, windows)


def samples(interval):
    return [(n / 8, bytes([n % 256]) * 32)
            for n in range(interval[0] * 8, interval[1] * 8)]


class SegmentTests(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.root = Path(tmp.name)
        self.key = {"source_sha256": "a", "profile": "one"}

    def test_partition_has_no_overlap_or_gap(self):
        self.assertEqual(windows(13, 6), [(0, 6), (6, 12), (12, 13)])
        with self.assertRaises(ValueError):
            windows(10, 0)
        with self.assertRaises(ValueError):
            windows(121, 6)

    def test_missing_duplicate_or_shifted_sample_refused(self):
        interval = (0, 1)
        good = samples(interval)
        for bad in (good[:-1], [good[0], *good[:-1]], [(0.01, good[0][1]), *good[1:]]):
            with self.assertRaises(ValueError):
                validate(bad, interval)

    def test_checkpoint_roundtrip_corruption_and_isolation(self):
        interval = (0, 1)
        publish_checkpoint(self.root, self.key, interval, samples(interval))
        self.assertEqual(load_checkpoint(self.root, self.key, interval), samples(interval))
        self.assertIsNone(load_checkpoint(self.root, {**self.key, "profile": "two"}, interval))
        self.assertIsNone(load_checkpoint(self.root, self.key, (1, 2)))
        file = checkpoint_path(self.root, self.key, interval)
        record = json.loads(file.read_bytes())
        record["body"]["samples"][0][1] = "ff" * 32
        file.write_text(json.dumps(record))
        self.assertIsNone(load_checkpoint(self.root, self.key, interval))
        # Even a valid checksum cannot admit a record with wrong identity.
        record["body"]["identity"]["profile"] = "other"
        record["sha256"] = digest(record["body"])
        file.write_text(json.dumps(record))
        self.assertIsNone(load_checkpoint(self.root, self.key, interval))

    def test_resume_reuses_only_complete_valid_windows(self):
        intervals = [(0, 1), (1, 2), (2, 3)]
        publish_checkpoint(self.root, self.key, intervals[0], samples(intervals[0]))
        checkpoint_path(self.root, self.key, intervals[1]).write_bytes(b"broken")
        with patch("decoder_segments.fingerprint", return_value="a"), \
                patch("decoder_segments.segment", side_effect=lambda path, interval: samples(interval)) as run:
            result, reused, decoded, _ = resume(Path("unused"), self.root, self.key, intervals)
        self.assertEqual(result, samples((0, 3)))
        self.assertEqual((reused, decoded), (1, 2))
        self.assertEqual(run.call_count, 2)

    def test_changed_source_refuses_checkpoint(self):
        with patch("decoder_segments.fingerprint", return_value="changed"):
            with self.assertRaises(ValueError):
                resume(Path("unused"), self.root, self.key, [(0, 1)])
