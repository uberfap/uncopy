"""Independent consumer validation and adversarial reference controls."""
import copy
import unittest
import tempfile
from pathlib import Path

from validate_pair_report import InvalidReport, load, validate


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

    def test_self_consistent_shortening_and_invalid_flags(self):
        for mutation in (
            lambda v: v["visual"].update(status="reported_profile"),
            lambda v: v["visual"]["evidence"]["matches"][0].update(ambiguous=1),
            lambda v: v["visual"]["evidence"]["matches"][0]["review"].update(pair_rank=True),
            lambda v: v["visual"]["evidence"]["matches"][0]["review"].update(higher_scored_overlap=0),
            lambda v: v["spatial"].update(continuous_coverage=True),
        ):
            r = visual()
            mutation(r)
            with self.assertRaises(InvalidReport):
                validate(r)
        for start, end in [(0, 1), (1, 2)]:
            r = visual()
            c = r["coverage"]["left"]["visual"]
            c["spans"][0].update(start_seconds=start, end_seconds=end)
            c.update(observed_seconds=1, ambiguous_seconds=1)
            with self.assertRaisesRegex(InvalidReport, "coverage"):
                validate(r)

    def test_nonfinite_exponents_and_duplicate_keys(self):
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            for data in ('{"ignore":1e999}', '{"a":1,"a":2}', '{"n":NaN}'):
                path.write_text(data, encoding="utf-8")
                with self.assertRaises(InvalidReport):
                    load(path)

    def test_reconstruct_stream_findings_and_audio_equality(self):
        r = base()
        profile = "reported_profile"
        r["track_findings"] = dict(status=profile, same_file_content=False)
        audio = r["decoded_audio_tracks"] = dict(
            status=profile, profile="native_rate_channels_f64le_sha256", limit_per_side=2,
            matches=[dict(left_index=1, right_index=3, equality="samples_layout_unknown")])
        for side, i, j in (("left", 1, 3), ("right", 3, 1)):
            metadata = dict(sample_rate=48000, channels=1, channel_layout=None)
            stream = dict(index=i, kind="audio", attached_picture=False, **metadata)
            r["track_inventory"][side] = dict(status=profile, streams=[stream])
            r["track_findings"][side] = [dict(index=i, finding=dict(status="counterparts_unverified", indices=[j]))]
            decode = dict(status="decoded", sha256="a" * 64, **metadata)
            counterpart = dict(index=j, equality="samples_layout_unknown")
            audio[side] = [dict(index=i, decode=decode, finding=dict(status="equal_samples", counterparts=[counterpart]))]
        validate(r)
        for mutation in (
            lambda d: d["track_findings"].update(same_file_content=True),
            lambda d: d["track_findings"]["left"][0]["finding"].update(status="same_file_content"),
            lambda d: d["track_inventory"]["left"]["streams"][0].update(attached_picture=True),
            lambda d: d["decoded_audio_tracks"]["left"][0]["decode"].update(channels=2),
            lambda d: d["decoded_audio_tracks"]["matches"][0].update(left_index=True),
            lambda d: d["decoded_audio_tracks"]["matches"].clear(),
            lambda d: d["decoded_audio_tracks"]["right"][0]["finding"]["counterparts"].clear(),
        ):
            changed = copy.deepcopy(r)
            mutation(changed)
            with self.assertRaises((InvalidReport, KeyError)):
                validate(changed)
        audio["matches"].clear()
        for side in ("left", "right"):
            audio[side][0]["finding"] = dict(status="no_equal_samples_reported")
        with self.assertRaisesRegex(InvalidReport, "inconsistent matches"):
            validate(r)
        audio["right"][0]["decode"]["sha256"] = "b" * 64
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
