"""Independent consumer validation and adversarial reference controls."""
import copy
import unittest
import tempfile
from pathlib import Path

from validate_pair_report import InvalidReport, load, pcm_edges, validate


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


def acoustic_edge():
    r = base()
    r["acoustic"] = {
        "status": "scope_unknown",
        "direct_records": [{"index": 0, "swapped": True}],
        "evidence": {"matches": [{
            "left": "b", "right": "a",
            "left_start_seconds": 1.024,
            "right_start_seconds": 0,
            "duration_seconds": 7.128,
        }]},
        "pcm_edge_probes": {
            "profile": "native_mono_pcm_s16le_decoded_ordinal_trailing_v1",
            "scope": "bounded_probe", "timeline": "zero_based_decoded_sample_ordinal",
            "continuous_coverage_verified": False,
            "max_probes": 2, "max_records_considered": 16, "max_decode_seconds": 30,
            "records_considered": 1, "unprobed_records": 0,
            "probes": [{
                "record_index": 0, "left_estimated_end_seconds": 7.128,
                "right_estimated_end_seconds": 8.152, "sample_rate": 48000,
                "left_stream_index": 1, "right_stream_index": 2,
                "left_start_sample": 330144, "right_start_sample": 379296,
                "evidence": {"status": "sample_difference_observed",
                             "left_first_different_sample": 336001,
                             "right_first_different_sample": 385153},
            }],
            "applied_end_caps": [{
                "record_index": 0, "left_end_seconds": 336001 / 48000,
                "right_end_seconds": 385153 / 48000,
            }],
        },
        "probe_capped_coverage": {
            "profile": "shorten_only_on_observed_native_pcm_difference_v1",
            "continuous_coverage_verified": False,
        },
    }
    for side, start, native_end in (("left", 0, 336001), ("right", 1.024, 385153)):
        c = r["coverage"][side]["acoustic"]
        c.update(scope="scope_unknown", observed_seconds=7.128,
                 spans=[{"start_seconds": start, "end_seconds": start + 7.128,
                         "status": "observed", "evidence_indices": [0]}])
        capped = copy.deepcopy(c)
        capped["spans"][0]["end_seconds"] = native_end / 48000
        capped["observed_seconds"] = native_end / 48000 - start
        r["acoustic"]["probe_capped_coverage"][side] = capped
    return r


class ConsumerTest(unittest.TestCase):
    def test_exact_only_and_swapped_visual(self):
        validate(base())
        validate(visual())

    def test_pcm_caps_are_sample_bound_paired_and_cannot_change_original_evidence(self):
        validate(acoustic_edge())
        for mutation in (
            lambda r: r["acoustic"]["pcm_edge_probes"]["probes"][0]["evidence"].update(right_first_different_sample=385154),
            lambda r: r["acoustic"]["pcm_edge_probes"]["probes"][0]["evidence"].update(status="inconclusive", reason="unknown"),
            lambda r: r["acoustic"]["pcm_edge_probes"]["probes"][0].update(left_start_sample=330145),
            lambda r: r["acoustic"]["pcm_edge_probes"]["applied_end_caps"][0].update(left_end_seconds=6.9),
            lambda r: r["acoustic"]["pcm_edge_probes"].update(applied_end_caps=[]),
            lambda r: r["acoustic"]["probe_capped_coverage"]["left"].update(scope="incomplete"),
            lambda r: r["acoustic"]["probe_capped_coverage"]["right"]["spans"][0].update(end_seconds=8.152),
            lambda r: r["coverage"]["left"]["acoustic"]["spans"][0].update(end_seconds=7.0),
        ):
            r = acoustic_edge()
            mutation(r)
            with self.assertRaises(InvalidReport):
                validate(r)

    def test_pcm_inventory_binds_native_edge_stream_when_available(self):
        r = acoustic_edge()
        for side, index in (("left", 1), ("right", 2)):
            r["track_inventory"][side] = dict(status="reported_profile", streams=[
                dict(index=0, kind="video", attached_picture=False),
                dict(index=index, kind="audio", attached_picture=False,
                     codec="pcm_s16le", channels=1, sample_rate=48000),
            ])
        validate(r)
        for side in ("left", "right"):
            for key, value in (("index", 5), ("codec", "aac"), ("channels", 2),
                               ("channels", True), ("sample_rate", 44100)):
                candidate = copy.deepcopy(r)
                candidate["track_inventory"][side]["streams"][1][key] = value
                with self.subTest(side=side, key=key, value=value):
                    with self.assertRaises(InvalidReport):
                        validate(candidate)
            candidate = copy.deepcopy(r)
            extra = dict(candidate["track_inventory"][side]["streams"][1], index=7)
            candidate["track_inventory"][side]["streams"].append(extra)
            with self.assertRaises(InvalidReport):
                validate(candidate)
        r["track_inventory"]["left"] = dict(status="unavailable")
        validate(r)

    def test_pcm_concrete_probes_cannot_switch_native_streams_or_sample_rates(self):
        report = acoustic_edge()
        section = report["acoustic"]
        edge = section["pcm_edge_probes"]
        section.pop("probe_capped_coverage")
        template = copy.deepcopy(edge["probes"][0])
        template.update(left_start_sample=None, right_start_sample=None,
                        evidence=dict(status="inconclusive", reason="offset_not_exact_native_samples"))
        edge.update(records_considered=2, unprobed_records=0, applied_end_caps=[],
                    probes=[template, dict(template, record_index=1)])
        records = {index: (copy.deepcopy(section["evidence"]["matches"][0]), True)
                   for index in range(2)}
        pcm_edges(report, records)
        for key, value in (("left_stream_index", 3), ("right_stream_index", 4),
                           ("sample_rate", 44100)):
            candidate = copy.deepcopy(report)
            candidate["acoustic"]["pcm_edge_probes"]["probes"][1][key] = value
            with self.subTest(key=key):
                with self.assertRaises(InvalidReport):
                    pcm_edges(candidate, records)

    def test_pcm_selection_uses_original_match_index_not_direct_array_order(self):
        # The producer and desktop reader choose the first two eligible
        # records by original match index, even if the direct array is reordered.
        report = acoustic_edge()
        section = report["acoustic"]
        edge = section["pcm_edge_probes"]
        section.pop("probe_capped_coverage")
        template = edge["probes"][0]
        edge.update(records_considered=2, unprobed_records=1, applied_end_caps=[])
        records = {index: (copy.deepcopy(section["evidence"]["matches"][0]), True)
                   for index in (2, 0, 1)}
        def probe(index):
            p = copy.deepcopy(template)
            p.update(record_index=index, sample_rate=None, left_stream_index=None,
                     right_stream_index=None, left_start_sample=None, right_start_sample=None,
                     evidence={"status": "inconclusive", "reason": "native_pcm_probe_unavailable"})
            return p
        edge["probes"] = [probe(0), probe(1)]
        pcm_edges(report, records)
        edge["probes"] = [probe(2), probe(0)]
        with self.assertRaises(InvalidReport):
            pcm_edges(report, records)
        edge["probes"] = [probe(0), probe(1)]
        section["probe_capped_coverage"] = None
        with self.assertRaises(InvalidReport):
            pcm_edges(report, records)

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
