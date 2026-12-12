import unittest
from audiovisual_evidence import associate, temporal_agreement


def visual(a="a", b="b", start=2, end=5, offset=4):
    return {"left": a, "right": b,
            "left_interval": {"start_seconds": start, "end_seconds": end},
            "right_interval": {"start_seconds": start + offset, "end_seconds": end + offset},
            "rate": 1.0, "offset_seconds": offset}


def audio(a="a", b="b", start=2, right=6):
    return {"left": a, "right": b, "left_start_seconds": start,
            "right_start_seconds": right, "duration_seconds": 3.0}


def reports(v, a):
    return ({"schema_version": 1, "visual_evidence_only": True, "matches": v, "issues": []},
            {"schema_version": 1, "audio_evidence_only": True, "time_origin": "decoded_pcm",
             "matches": a, "issues": []})


class AudiovisualEvidenceTest(unittest.TestCase):
    def test_pair_only_without_origins(self):
        v, a = reports([visual(), visual("a", "c")], [audio(), audio("b", "c")])
        r = associate(v, a)
        self.assertEqual(r["pair_counts"], {"both": 1, "visual_only": 1, "audio_only": 1})
        self.assertEqual(r["pairs_with_time_map_agreement"], 0)

    def test_correct_origins_and_reversed_pair(self):
        v, a = reports([visual()], [audio("b", "a", start=5, right=2)])
        r = associate(v, a, {"a": 0, "b": 1})
        self.assertEqual(r["pairs_with_time_map_agreement"], 1)
        pair = r["pairs"][0]["time_map_associations"][0]
        self.assertEqual(pair["common_duration_seconds"], 3)
        self.assertEqual(pair["max_time_map_residual_seconds"], 0)

    def test_wrong_or_missing_origins_do_not_claim_agreement(self):
        v, a = reports([visual()], [audio()])
        for origins in ({"a": 0}, {"a": 0, "b": 1}):
            self.assertEqual(associate(v, a, origins)["pairs_with_time_map_agreement"], 0)

    def test_separated_intervals_do_not_claim_agreement(self):
        v, a = reports([visual()], [audio(start=20, right=24)])
        self.assertEqual(associate(v, a, {"a": 0, "b": 0})["pairs_with_time_map_agreement"], 0)

    def test_rate_drift_not_hidden(self):
        result = temporal_agreement(((0, 4), (0, 8), 2, 0),
                                    ((0, 4), (0, 4), 1, 0), 0.15)
        self.assertEqual(result["status"], "time_maps_differ")

    def test_invalid_audio_schema_rejected(self):
        v, a = reports([], [])
        a["time_origin"] = "video_pts"
        with self.assertRaises(ValueError):
            associate(v, a)
