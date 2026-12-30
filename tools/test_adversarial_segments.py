import copy
from pathlib import Path
import tempfile
import unittest

from adversarial_segments import compare_segments
from adversarial_media import score, check_classifications
from test_validate_pair_report import base


def records(*pairs, mode="visual", reverse=False):
    def record(left, right, seconds):
        if reverse:
            left, right = right, left
        if mode == "acoustic":
            return {
                "left_start_seconds": left,
                "right_start_seconds": right,
                "duration_seconds": seconds,
            }
        return {
            "left_interval": {"start_seconds": left, "end_seconds": left + seconds},
            "right_interval": {"start_seconds": right, "end_seconds": right + seconds},
        }

    return {
        "direct_records": [{"index": n, "swapped": reverse} for n in range(len(pairs))],
        "evidence": {"matches": [record(*p) for p in pairs]},
    }


class SegmentTruth(unittest.TestCase):
    def test_overlap_direction_and_wrong_offset(self):
        section = records((0, 5, 3), (0, 0, 3), mode="acoustic", reverse=True)
        result = compare_segments("HL", "acoustic", section)
        self.assertEqual(result["expected"][0]["overlap_seconds"], 3)
        self.assertEqual(result["records_outside_truth"], [
            {"record_index": 1, "kind": "wrong_offset", "seconds_outside_truth": 3},
        ])

    def test_reordered_scene_coverage_is_not_one_match(self):
        section = records((0, 4, 4), (0.25, 4.25, 3), (8, 0, 3))
        result = compare_segments("AJ", "visual", section)
        self.assertEqual(
            [x["overlap_seconds"] for x in result["expected"]], [4, 0, 3, 0]
        )
        self.assertEqual(result["records_outside_truth"], [])

    def test_crossing_unique_replacement_is_overextension(self):
        section = records((0, 0, 16))
        result = compare_segments("AN", "visual", section)
        self.assertEqual([x["overlap_seconds"] for x in result["expected"]], [7, 7])
        self.assertEqual(result["records_outside_truth"], [
            {"record_index": 0, "kind": "overextended", "seconds_outside_truth": 2},
        ])

    def test_offset_tolerance_does_not_forgive_endpoint_overextension(self):
        section = records((0, 5, 3.025))
        result = compare_segments("HL", "visual", section)
        self.assertAlmostEqual(result["records_outside_truth"][0]["seconds_outside_truth"], 0.025)


def limited_fixture(root, pair, found):
    """Full report fixture with valid interval references and explicit scope."""
    r = base()
    paths = [str(root / "media" / (key + ".mov")) for key in pair]
    for side, path in zip(("left", "right"), paths):
        r[side]["path"] = path
        r["track_inventory"][side] = {"status": "reported_profile", "streams": []}
        r["coverage"][side]["visual"].update(
            scope="incomplete", duration_seconds=2.0,
            observed_seconds=2.0 if found else 0.0, ambiguous_seconds=0.0,
            unconfirmed_seconds=0.0 if found else 2.0,
            observed_fraction=1.0 if found else 0.0,
            spans=[{"start_seconds": 0.0, "end_seconds": 2.0,
                    "status": "observed" if found else "unconfirmed",
                    "evidence_indices": [0] if found else []}])
        r["coverage"][side]["acoustic"]["scope"] = "scope_unknown"
    r["exact"] = {"status": "reported_profile", "evidence": {"status": "no_group_reported"}}
    r["decoded_audio_tracks"] = {"status": "reported_profile",
                                 "profile": "native_rate_channels_f64le_sha256",
                                 "limit_per_side": 1, "matches": [], "left": [], "right": []}
    r["acoustic"] = {"status": "scope_unknown", "direct_records": [], "evidence": {"matches": []}}
    r["visual"] = {
        "status": "incomplete", "direct_records": [{"index": 0, "swapped": False}] if found else [],
        "evidence": {
            "issues": [], "partial_videos": [], "timeline_recovered": [],
            "paths_may_be_lossy": False, "suppressed_lookups": 0, "suppressed_rate_groups": 0,
            "withheld_fine_motion_runs": 3,
            "videos": [{"path": p, "duration_seconds": 2.0} for p in paths],
            "matches": ([{"left": paths[0], "right": paths[1], "ambiguous": False,
                          "left_interval": {"start_seconds": 0., "end_seconds": 2.},
                          "right_interval": {"start_seconds": 0., "end_seconds": 2.}}] if found else []),
        },
    }
    return r


class MotionScope(unittest.TestCase):
    def test_explicit_limit_keeps_positive_and_unresolved_negative(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            positive = score(limited_fixture(root, "AD", True), "AD", root)
            self.assertEqual(positive["visual"], {"classification": "TP", "scope": "incomplete",
                                                   "limits": {"withheld_fine_motion_runs": 3}})
            check_classifications({"AD": positive})
            negative = score(limited_fixture(root, "AQ", False), "AQ", root)
            self.assertEqual(negative["visual"]["classification"], "unresolved")
            check_classifications({"AQ": negative})

    def test_missing_positive_and_false_positive_still_fail(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            missing = score(limited_fixture(root, "AD", False), "AD", root)
            self.assertEqual(missing["visual"]["classification"], "unresolved")
            with self.assertRaisesRegex(SystemExit, "Missing direct control match"):
                check_classifications({"AD": missing})
            wrong = score(limited_fixture(root, "AQ", True), "AQ", root)
            self.assertEqual(wrong["visual"]["classification"], "FP")
            with self.assertRaisesRegex(SystemExit, "Unexpected cross-source evidence"):
                check_classifications({"AQ": wrong})

    def test_unexplained_or_other_incomplete_reasons_rejected(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            baseline = limited_fixture(root, "AD", True)
            for mutation in (
                {"withheld_fine_motion_runs": 0},
                {"withheld_fine_motion_runs": True},
                {"withheld_fine_motion_runs": -1},
                {"issues": [{"path": "unreadable"}]},
                {"partial_videos": [{"path": "partial"}]},
                {"timeline_recovered": ["changed"]},
                {"paths_may_be_lossy": True},
                {"suppressed_lookups": 1},
                {"suppressed_lookups": False},
                {"suppressed_rate_groups": 1},
                {"withheld_crop_motion_runs": 1},
                {"crop_adaptive": {"unresolved": True}},
                {"saturation_replay": {"unresolved": True}},
                {"videos": [{"path": "wrong", "duration_seconds": 2.0}] * 2},
            ):
                candidate = copy.deepcopy(baseline)
                candidate["visual"]["evidence"].update(mutation)
                with self.subTest(mutation=mutation), self.assertRaisesRegex(ValueError, "unexplained incomplete"):
                    score(candidate, "AD", root)


    def test_visual_report_must_not_hide_withheld_scope(self):
        with tempfile.TemporaryDirectory() as d:
            root = Path(d).resolve()
            for status, expected in (("reported_profile", "motion withheld without incomplete"),
                                     ("scope_unknown", "missing or incomplete visual")):
                r = limited_fixture(root, "AQ", False)
                r["visual"]["status"] = status
                for side in ("left", "right"):
                    r["coverage"][side]["visual"]["scope"] = status
                with self.subTest(status=status), self.assertRaisesRegex(ValueError, expected):
                    score(r, "AQ", root)


if __name__ == "__main__":
    unittest.main()
