import unittest
from audio_controls import NAMES, summarize


def report(matches, issues=None):
    return dict(schema_version=1, audio_evidence_only=True, time_origin="decoded_pcm",
                matches=matches, issues=issues or [], decoded_files=len(NAMES),
                fingerprint_frames=10, indexed_landmarks=20, suppressed_lookups=0,
                suppressed_offsets=0, suppressed_hypotheses=0)


def match(a, b, start=0, end=0):
    return dict(left=a, right=b, left_start_seconds=start,
                right_start_seconds=end, duration_seconds=3.0)


class AudioControlsTest(unittest.TestCase):
    def test_known_positive_and_negative_pair_counts(self):
        positive = match("reference.wav", "excerpt.wav", 2.560, 0)
        negative = match("noise-a.wav", "noise-b.wav")
        result = summarize(report([positive, negative, negative]))
        self.assertTrue(result["positive"]["detected"])
        self.assertEqual(result["negative_pairs"], 35)
        self.assertEqual(result["eligible_negative_pairs"], 35)
        self.assertEqual(result["negative_pairs_flagged"], 1)
        self.assertEqual(result["negative_candidates"], 2)

    def test_decode_issues_exclude_unobservable_pairs(self):
        result = summarize(report([], [{"path": "noise-a.wav"}]))
        self.assertEqual(result["eligible_negative_pairs"], 27)
        self.assertEqual(result["decode_issues"], 1)

    def test_unexpected_pair_rejected(self):
        with self.assertRaises(ValueError):
            summarize(report([match("unexpected.wav", "noise-b.wav")]))
