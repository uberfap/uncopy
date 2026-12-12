import unittest
from audio_benchmark import evaluate, signal_stats, stratify_signal


class AudioBenchmarkTest(unittest.TestCase):
    def report(self, matches, issues=None):
        return dict(schema_version=1, audio_evidence_only=True, time_origin="decoded_pcm",
                    matches=matches, issues=issues or [], decoded_files=2,
                    fingerprint_frames=10, indexed_landmarks=20, suppressed_lookups=0,
                    suppressed_offsets=0, suppressed_hypotheses=0)

    def test_signal_statistics(self):
        import struct
        self.assertEqual(signal_stats(bytes(2048)), {"rms_pcm16": 0.0,
                         "zero_sample_fraction": 1.0, "digital_silence": True,
                         "quiet_windows": 1, "quiet_windows_rms8": 1, "windows": 1})
        loud = struct.pack("<h", 1000) * 1024
        self.assertEqual(signal_stats(loud)["quiet_windows"], 0)

    def test_silence_strata_keep_unknown_separate(self):
        def row(silent, detected):
            s = {"digital_silence": silent}
            return {"duration_seconds": 1.5, "detected": detected, "decode_issue": False,
                    "diagnostics": {"reference_signal": s, "excerpt_signal": s}}
        result = stratify_signal([row(True, False), row(False, True),
                                 row(False, False), {"duration_seconds": 1.5,
                                 "detected": False, "decode_issue": False}])
        self.assertEqual(result["non_silent"]["recall"], 0.5)
        self.assertEqual(result["digital_silence"]["cases"], 1)
        self.assertIsNone(result["digital_silence"]["recall"])
        self.assertEqual(result["unknown"]["cases"], 1)

    def test_reverse_path_order_and_duplicate_candidates(self):
        m = dict(left="excerpt-000-0.m4a", right="ref-000.wav",
                 left_start_seconds=0.0, right_start_seconds=2.373, duration_seconds=1.5)
        report = self.report([m, m, dict(m, right="other.wav")])
        result = evaluate(report, [("ref-000.wav", "excerpt-000-0.m4a", 1.5, 2.373)])
        self.assertEqual(result["strata"]["1.5"]["recall"], 1)
        self.assertEqual(result["cases"][0]["aligned_candidates"], 2)
        self.assertEqual(result["unlabeled_pair_candidates"], 1)

    def test_wrong_offset_and_decode_issue(self):
        m = dict(left="ref.wav", right="excerpt.m4a", left_start_seconds=8,
                 right_start_seconds=0, duration_seconds=3)
        result = evaluate(self.report([m], [{"path": "ref.wav"}]),
                          [("ref.wav", "excerpt.m4a", 3.0, 2.0)])
        self.assertEqual(result["strata"]["3.0"]["recall"], 0)
        self.assertEqual(result["strata"]["3.0"]["decode_issues"], 1)


if __name__ == "__main__":
    unittest.main()
