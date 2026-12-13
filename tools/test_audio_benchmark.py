import unittest
from audio_benchmark import diagnostic_outcomes, evaluate, signal_stats, stratify_signal


class AudioBenchmarkTest(unittest.TestCase):
    def report(self, matches, issues=None):
        return dict(schema_version=1, audio_evidence_only=True, time_origin="decoded_pcm",
                    matches=matches, issues=issues or [], decoded_files=2,
                    fingerprint_frames=10, indexed_landmarks=20, suppressed_lookups=0,
                    suppressed_offsets=0, suppressed_hypotheses=0)

    def test_performance_metrics_optional_for_older_reports(self):
        report = self.report([])
        self.assertIsNone(evaluate(report, [])["performance"])
        report["performance"] = {"decode_ms": 12, "peak_query_offsets": 3}
        self.assertEqual(evaluate(report, [])["performance"], report["performance"])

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

    def test_diagnostic_outcomes_distinguish_alignment_and_retrieval(self):
        def row(**kwargs):
            return dict(detected=False, decode_issue=False, **kwargs)
        run = dict(left_start_seconds=0.0, right_start_seconds=2.373,
                   duration_seconds=1.5)
        trial = dict(runs=[run], pair_rank=2, landmark_votes=17,
                     jointly_informative=20)
        rows = [row(diagnostics={"offset_trials": [trial]}),
                row(diagnostics={"offset_trials": [dict(trial, runs=[])]}),
                row(diagnostics={"offset_trials": [dict(trial, runs=[],
                                                         jointly_informative=0)]}),
                row(), dict(detected=True, decode_issue=False),
                dict(detected=True, decode_issue=True)]
        truths = [("ref.wav", "excerpt.m4a", 1.5, 2.373)] * len(rows)
        summary = diagnostic_outcomes(truths, rows)
        self.assertEqual(summary["counts"], {
            "aligned_oracle_run": 1, "no_aligned_oracle_run": 1,
            "no_jointly_informative_windows": 1, "diagnostics_unavailable": 1,
            "detected": 1, "decode_issue": 1})
        self.assertEqual(summary["by_duration"]["1.5"], summary["counts"])
        self.assertEqual(rows[0]["aligned_oracle_best_pair_rank"], 2)
        self.assertEqual(rows[0]["aligned_oracle_max_votes"], 17)
        self.assertIsNone(rows[1]["aligned_oracle_best_pair_rank"])

    def test_diagnostic_oracle_requires_interval_coverage(self):
        run = dict(left_start_seconds=0.0, right_start_seconds=2.373,
                   duration_seconds=0.2)
        trial = dict(runs=[run], pair_rank=1, landmark_votes=50,
                     jointly_informative=20)
        row = dict(detected=False, decode_issue=False,
                   diagnostics={"offset_trials": [trial]})
        diagnostic_outcomes([("ref.wav", "excerpt.m4a", 1.5, 2.373)], [row])
        self.assertEqual(row["diagnostic_outcome"], "no_aligned_oracle_run")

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
