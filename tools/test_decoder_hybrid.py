"""Pure controls for audio proposals, bounded union, and visual independence."""
import unittest

from decoder_hybrid import audio_offsets, candidate_union
from decoder_progressive import FEATURE_BYTES, verify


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
        self.assertEqual(result[0], dict(offset=4, rotation=1, visual=True, audio=True))
        self.assertEqual(result[1], dict(offset=9, rotation=3, visual=True, audio=False))
        self.assertEqual(len(candidate_union(visual, [])), 2)
        self.assertTrue(all(c["audio"] for c in candidate_union([], [4])))

    def test_shared_audio_cannot_verify_unrelated_visual_content(self):
        source = [(i, bytes(FEATURE_BYTES)) for i in range(10)]
        query = [(i, bytes([255]) * FEATURE_BYTES) for i in range(4)]
        candidates = candidate_union([], [0, 1, 2])
        self.assertTrue(candidates)
        self.assertFalse(any(verify(source, query, c) for c in candidates))


if __name__ == "__main__":
    unittest.main()
