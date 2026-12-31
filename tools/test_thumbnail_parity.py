import copy
import unittest
from thumbnail_parity import verify_motion_filtering


def match(left, right, start, offset):
    def interval(t): return {"start_seconds": t, "end_seconds": t+5, "coverage": .5}
    return {"left": left, "right": right, "left_interval": interval(start),
            "right_interval": interval(start+offset), "offset_seconds": offset,
            "aligned_positions": [[start+i, start+offset+i] for i in range(5)],
            "rate": 1.0, "transform": "Identity", "spatial_match": "FullFrame",
            "mean_rgb_error": 2.0, "ambiguous": False, "review": {"score": 1}}


def report(matches):
    return dict(schema_version=1, visual_evidence_only=True, uncopy_version="test",
                sampling_hz=4, videos=[], partial_videos=[], timeline_recovered=[],
                matches=matches, issues=[], suppressed_lookups=0, suppressed_rate_groups=0,
                metrics={"matching": [dict(sampling_hz=4, query_samples=30,
                                            rgb_comparisons=100, offset_candidates=10,
                                            suppressed_lookups=0, index_seconds=1,
                                            query_seconds=1)]})


class MotionFilterParity(unittest.TestCase):
    def setUp(self):
        self.true = [match("source.mp4", "padded.mkv", 0, 0),
                     match("turn.mp4", "source.mp4", 0, 11.375)]
        self.a = report(self.true + [match("source.mp4", "padded.mkv", 4, -4),
                                      match("source.mp4", "padded.mkv", 8, -8)])
        self.b = report(copy.deepcopy(self.true))
        self.b["withheld_fine_motion_runs"] = 2

    def test_stricter_retrieval_preserves_plants_and_allows_derived_review_change(self):
        self.b["matches"][0]["review"]["score"] = 2
        got = verify_motion_filtering(self.a, self.b)
        self.assertEqual(got["candidate_localization"]["off_target_records"], 0)

    def test_missing_plant_fails(self):
        self.b["matches"].pop()
        with self.assertRaises(ValueError): verify_motion_filtering(self.a, self.b)

    def test_changed_measured_plant_fails(self):
        self.b["matches"][0]["mean_rgb_error"] += 1
        with self.assertRaises(ValueError): verify_motion_filtering(self.a, self.b)

    def test_new_off_target_offset_neighborhood_fails(self):
        self.b["matches"].append(match("source.mp4", "padded.mkv", 16, -16))
        with self.assertRaises(ValueError): verify_motion_filtering(self.a, self.b)

    def test_reselected_prior_off_target_neighborhood_allowed(self):
        self.b["matches"].append(match("source.mp4", "padded.mkv", 4.1, -4.1))
        verify_motion_filtering(self.a, self.b)

    def test_diagnostics_and_invariants_required(self):
        self.b["withheld_fine_motion_runs"] = 0
        with self.assertRaises(ValueError): verify_motion_filtering(self.a, self.b)
        self.b["withheld_fine_motion_runs"] = 2
        self.b["metrics"]["matching"][0]["offset_candidates"] += 1
        with self.assertRaises(ValueError): verify_motion_filtering(self.a, self.b)

    def test_fixture_allowance_does_not_ignore_other_scope_changes(self):
        self.b["saturation_replay"] = {"unresolved": True}
        with self.assertRaises(ValueError): verify_motion_filtering(self.a, self.b)

if __name__ == "__main__": unittest.main()
