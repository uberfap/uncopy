import unittest
from audio_compare import compare


def report(matches, total=100):
    return dict(schema_version=1, audio_evidence_only=True, time_origin="decoded_pcm",
                matches=matches, issues=[], decoded_files=2, fingerprint_frames=10,
                indexed_landmarks=20, suppressed_lookups=0, suppressed_offsets=0,
                suppressed_hypotheses=0,
                performance=dict(discovery_ms=0, decode_ms=total, index_ms=0,
                                 search_ms=0, verification_ms=0))


class AudioCompareTest(unittest.TestCase):
    def test_exact_evidence_and_speed(self):
        match = {"left": "private/a.wav", "right": "private/b.wav"}
        result = compare(report([match]), report([match], 25))
        self.assertTrue(result["evidence_equal"])
        self.assertEqual(result["speedup"], 4)
        self.assertNotIn("private", str(result))

    def test_order_and_duplicates_are_detected(self):
        a, b = {"id": 1}, {"id": 2}
        result = compare(report([a, b]), report([b, a]))
        self.assertFalse(result["evidence_equal"])
        self.assertEqual(result["removed_matches"], 0)
        self.assertEqual(result["added_matches"], 0)
        result = compare(report([a, a]), report([a, b]))
        self.assertEqual(result["removed_matches"], 1)
        self.assertEqual(result["added_matches"], 1)

    def test_changed_counters_and_missing_timing(self):
        before, after = report([]), report([])
        after["suppressed_offsets"] = 1
        del after["performance"]
        result = compare(before, after)
        self.assertFalse(result["evidence_equal"])
        self.assertEqual(result["changed_retrieval_counters"]["suppressed_offsets"],
                         {"before": 0, "after": 1})
        self.assertIsNone(result["speedup"])

    def test_rejects_non_audio_schema(self):
        before, after = report([]), report([])
        after["audio_evidence_only"] = False
        with self.assertRaises(ValueError):
            compare(before, after)
