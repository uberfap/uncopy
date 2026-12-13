"""Independent consumer validation and adversarial reference controls."""
import copy
import unittest

from validate_pair_report import InvalidReport, validate


def base():
    blank = {
        "scope": "not_requested", "duration_seconds": None,
        "observed_seconds": 0.0, "ambiguous_seconds": 0.0,
        "unconfirmed_seconds": None, "observed_fraction": None, "spans": [],
    }
    missing = {"status": "not_requested"}
    return {
        "format": "uncopy.pair-analysis", "schema_version": 1,
        "paths_may_be_lossy": False,
        "left": {"path": "a", "blake3": "0" * 64, "size_bytes": 1},
        "right": {"path": "b", "blake3": "1" * 64, "size_bytes": 2},
        "exact": missing, "visual": missing, "acoustic": missing, "spatial": missing,
        "track_inventory": {"left": missing, "right": missing},
        "track_findings": missing, "decoded_audio_tracks": missing,
        "coverage": {side: {m: copy.deepcopy(blank) for m in ("visual", "acoustic")} for side in ("left", "right")},
    }


def visual():
    r = base()
    r["visual"] = {
        "status": "incomplete",
        "direct_records": [{"index": 0, "swapped": True}],
        "evidence": {"matches": [{
            "left": "b", "right": "a", "ambiguous": True,
            "left_interval": {"start_seconds": 4.0, "end_seconds": 6.0},
            "right_interval": {"start_seconds": 0.0, "end_seconds": 2.0},
            "review": {"pair_rank": 1, "score": 1.0, "higher_scored_overlap": False},
        }]},
        "review": {
            "profile": "original_rank_partition_v1", "priority_indices": [0],
            "competing_indices": [], "unranked_indices": [], "coverage_uses_all_records": True,
        },
    }
    for side, start in (("left", 0.0), ("right", 4.0)):
        r["coverage"][side]["visual"].update(
            scope="incomplete", observed_seconds=2.0, ambiguous_seconds=2.0,
            spans=[{"start_seconds": start, "end_seconds": start + 2.0,
                    "status": "ambiguous", "evidence_indices": [0]}],
        )
    return r


class ConsumerTest(unittest.TestCase):
    def test_exact_only_and_swapped_visual(self):
        validate(base())
        validate(visual())

    def test_invalid_cross_references(self):
        for mutation in (
            lambda r: r["visual"]["direct_records"][0].update(swapped=False),
            lambda r: r["visual"]["review"].update(priority_indices=[]),
            lambda r: r["coverage"]["left"]["visual"]["spans"][0].update(evidence_indices=[1]),
            lambda r: r["coverage"]["right"]["visual"]["spans"][0].update(start_seconds=3.0),
            lambda r: r["coverage"]["left"]["visual"].update(observed_seconds=3.0),
            lambda r: r["coverage"]["left"]["visual"]["spans"][0].update(status="observed"),
        ):
            r = visual()
            mutation(r)
            with self.assertRaises(InvalidReport):
                validate(r)

    def test_unknown_version(self):
        r = base()
        r["schema_version"] = 2
        with self.assertRaises(InvalidReport):
            validate(r)

    def test_spatial_does_not_imply_continuous_coverage(self):
        r = base()
        r["spatial"] = {"status": "reported_profile", "continuous_coverage": True}
        with self.assertRaises(InvalidReport):
            validate(r)


if __name__ == "__main__":
    unittest.main()
