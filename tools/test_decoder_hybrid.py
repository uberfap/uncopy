"""Pure controls for audio proposals, bounded union, and visual independence."""
import unittest

from unittest.mock import patch

from decoder_hybrid import (
    audio_offsets, candidate_union, coalesce, covered_proposals,
    packet_offset, replay_windows,
)
from decoder_progressive import FEATURE_BYTES, grid_identity, verify


def match(left, right, left_start, right_start, duration=5):
    return dict(left=left + ".wav", right=right + ".wav",
                left_start_seconds=left_start, right_start_seconds=right_start,
                duration_seconds=duration)


def report(matches):
    return dict(schema_version=1, audio_evidence_only=True,
                time_origin="decoded_pcm", issues=[], matches=matches)


class HybridTests(unittest.TestCase):
    def test_acoustic_offsets_support_both_report_directions(self):
        rows = [match("source", "clip", 18, 0),
                match("clip", "source", 0.125, 18.125),
                match("other", "clip", 10, 0)]
        result = audio_offsets(report(rows), {"clip": 40, "silent": 40}, 288)
        self.assertEqual(result["clip"], [143, 144, 145])
        self.assertEqual(result["silent"], [])

    def test_bounds_and_peak_budget(self):
        rows = [match("source", "clip", 0, 0, 6),
                match("source", "clip", 31, 0, 5),
                match("source", "clip", 10, 0, 3),
                match("source", "clip", 34, 0, 10),
                match("source", "clip", 0, 10, 10)]
        self.assertEqual(audio_offsets(report(rows), {"clip": 40}, 288)["clip"],
                         [0, 1, 247, 248])

    def test_invalid_acoustic_reports_refused(self):
        for field, value in (("schema_version", 2), ("audio_evidence_only", False),
                             ("time_origin", "unknown"), ("issues", ["failed"])):
            invalid = report([])
            invalid[field] = value
            with self.assertRaises(ValueError):
                audio_offsets(invalid, {"clip": 40}, 288)
        for start, duration in ((float("nan"), 5), (-1, 5), (1, 0)):
            with self.assertRaises(ValueError):
                audio_offsets(report([match("source", "clip", start, 0, duration)]),
                              {"clip": 40}, 288)

    def test_union_retains_visual_candidates_and_marks_provenance(self):
        visual = [{"offset": 4, "rotation": 1}, {"offset": 9, "rotation": 3}]
        result = candidate_union(visual, [4, 5])
        self.assertEqual(len(result), 9)
        self.assertEqual(result[0], dict(offset=4, rotation=1, visual=True, audio=True, packet=False, replay=False))
        self.assertEqual(result[1], dict(offset=9, rotation=3, visual=True, audio=False, packet=False, replay=False))
        self.assertEqual(len(candidate_union(visual, [])), 2)
        self.assertTrue(all(c["audio"] for c in candidate_union([], [4])))

    def test_packet_votes_require_unique_in_bounds_aligned_peak(self):
        query = {i: i / 8 for i in range(8)}
        def offset(delta, limit=8):
            return packet_offset({i: delta + query[i] for i in range(limit)}, query, 40, 288)
        self.assertEqual(offset(0), 0)
        self.assertEqual(offset(31), 248)
        for delta in [-1, 31.125, 3.02]:
            self.assertIsNone(offset(delta))
        self.assertIsNone(offset(1, 3))
        tied = {i: query[i] + (3 if i < 4 else 4) for i in query}
        self.assertIsNone(packet_offset(tied, query, 40, 288))

    def test_packet_and_replayed_provenance_never_imply_verification(self):
        result = candidate_union([], [0], 0, [{"offset": 0, "rotation": 1}])
        self.assertEqual(len(result), 4)
        self.assertTrue(all(c["packet"] and c["audio"] for c in result))
        self.assertEqual([c["rotation"] for c in result if c["replay"]], [1])
        self.assertEqual(candidate_union([], []), [])

    def test_window_union_handles_containment_adjacency_and_gaps(self):
        self.assertEqual(coalesce([], 40), [])
        windows = [(20, 40), (1, 10), (6, 12), (1, 10), (3, 5), (12, 14)]
        self.assertEqual(coalesce(windows, 40), [(1, 14), (20, 40)])
        for interval in [(-1, 2), (1, 1), (2, 1), (0, 41), (0.25, 3)]:
            with self.assertRaises(ValueError):
                coalesce([interval], 40)

    def test_replay_search_requires_complete_coverage_before_ranking(self):
        value = bytes(FEATURE_BYTES)
        frames = [(t, value) for t in (0, 1, 3, 4, 5)]
        query = [(i, value) for i in range(3)]
        rows = covered_proposals(frames, query, 6, [(0, 2), (3, 6)])
        self.assertEqual([r["offset"] for r in rows], [3] * 4)
        self.assertEqual(covered_proposals(frames, query, 6, [(0, 2)]), [])

    @patch("decoder_hybrid.read_grids")
    def test_replay_refuses_missing_shifted_or_changed_samples(self, read):
        reference = {1: grid_identity((0.125, b"a"))}
        for grids in [[], [(1, (0.126, b"a"))], [(1, (0.125, b"b"))]]:
            read.return_value = grids, 0
            with self.assertRaises(ValueError):
                replay_windows("source", [(1, 2)], reference)
        self.assertEqual(replay_windows("source", [], reference), [])

    def test_shared_audio_cannot_verify_unrelated_visual_content(self):
        source = [(i, bytes(FEATURE_BYTES)) for i in range(10)]
        query = [(i, bytes([255]) * FEATURE_BYTES) for i in range(4)]
        candidates = candidate_union([], [0, 1, 2])
        self.assertTrue(candidates)
        self.assertFalse(any(verify(source, query, c) for c in candidates))


if __name__ == "__main__":
    unittest.main()
