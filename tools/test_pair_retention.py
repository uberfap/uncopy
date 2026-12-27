"""Offline and opt-in real CLI checks for the directional review."""
import itertools
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

from pair_retention import audio_capacity, audio_format_differences, maximum_pairs, review, text_review
from test_validate_pair_report import base, visual
from validate_pair_report import InvalidReport


class Retention(unittest.TestCase):
    def test_capacity_matches_exhaustive_partial_assignments(self):
        edges = list(itertools.product(range(3), repeat=2))
        assignments = [set(p) for size in range(4)
                       for aa in itertools.combinations(range(3), size)
                       for bb in itertools.permutations(range(3), size)
                       for p in (zip(aa, bb),)]
        for mask in range(1 << len(edges)):
            graph = {e for i, e in enumerate(edges) if mask & (1 << i)}
            self.assertEqual(maximum_pairs(graph), max(len(a) for a in assignments if a <= graph))

    def test_status_not_zero_and_no_implicit_source_io(self):
        r = review(base())
        self.assertIn("not_requested", text_review(r))
        for d in r["directions"]:
            self.assertIsNone(d["role_slots"])
            self.assertEqual(d["audio_pairing"], {"status": "not_requested"})
            for c in d["original_estimated_coverage"].values():
                self.assertIsNone(c["observed_seconds"])
                self.assertIsNone(c["unconfirmed_ranges"])
        raw = base()
        raw["left"]["path"] = "missing\nfile"
        raw["right"].update(size_bytes=1, blake3="0" * 64)
        self.assertTrue(review(raw)["same_reported_size_and_blake3"])
        self.assertIn(r"missing\nfile", text_review(review(raw)))

    def test_incomplete_timeline_is_not_a_known_gap(self):
        r = review(visual())
        for d in r["directions"]:
            v = d["original_estimated_coverage"]["visual"]
            self.assertEqual(v["observed_seconds"], 2)
            self.assertEqual(v["ambiguous_seconds"], 2)
            self.assertIsNone(v["unconfirmed_seconds"])
            self.assertIsNone(v["unconfirmed_ranges"])

    def test_incomplete_inventory_never_establishes_absence(self):
        raw = base()
        raw["track_inventory"]["left"] = {"status": "reported_profile", "streams": [
            {"index": 1, "kind": "video", "attached_picture": True},
            {"index": 3, "kind": "unknown", "attached_picture": False}]}
        raw["track_inventory"]["right"] = {"status": "unavailable"}
        d = review(raw)["directions"][1]
        self.assertEqual([x["role"] for x in d["role_slots"]], ["attached_picture", "unknown"])
        self.assertTrue(all(x["kept_count"] is None for x in d["role_slots"]))
        self.assertTrue(all(x["minimum_without_separate_reported_role_slot"] is None for x in d["role_slots"]))

    def test_format_differences_require_complete_comparable_metadata(self):
        def inv(*rows):
            return {"status": "reported_profile", "streams": [
                {"index": i, "kind": "audio", "channels": channels, "sample_rate": rate}
                for i, (channels, rate) in enumerate(rows)]}
        source = inv((6, 48000), (1, 96000))
        kept = inv((2, 44100), (1, 48000))
        self.assertEqual(audio_format_differences(source, kept), [
            {"index": 0, "field": "channels", "source_value": 6, "maximum_reported_in_retained": 2},
            {"index": 1, "field": "sample_rate", "source_value": 96000, "maximum_reported_in_retained": 48000},
        ])
        self.assertEqual(audio_format_differences(source, inv((2, None), (None, 44100))), [])
        self.assertIsNone(audio_format_differences(source, {"status": "unavailable"}))

    def test_audio_union_unknown_layout_and_budget(self):
        r = {"status": "incomplete", "left": [{"decode": {"status": s}} for s in ("decoded", "decoded", "failed")],
             "right": [{"decode": {"status": s}} for s in ("decoded", "decoded", "budget_skipped")],
             "matches": [{"left_index": a, "right_index": b, "equality": q} for a,b,q in (
                 (0,0,"samples_layout_unknown"),(1,0,"samples_and_reported_layout"))]}
        c = audio_capacity(r)
        self.assertEqual((c["known_sample_pairs"], c["known_sample_and_layout_pairs"],
                          c["possible_pairs_upper_bound"]), (1,1,3))
        r["right"][2]["decode"]["status"] = "decoded"
        self.assertEqual(audio_capacity(r)["possible_pairs_upper_bound"], 2)

    def test_invalid_input_rejected(self):
        raw = visual()
        raw["coverage"]["left"]["visual"]["spans"][0]["evidence_indices"] = [5]
        with self.assertRaises(InvalidReport):
            review(raw)


@unittest.skipUnless(os.environ.get("UNCOPY_BIN") and shutil.which("ffmpeg") and shutil.which("ffprobe"),
                     "set UNCOPY_BIN to run the generated end-to-end CLI gate")
class MediaRetention(unittest.TestCase):
    def test_multiplicity_changed_audio_missing_subtitle_and_attached_file(self):
        binary = os.path.abspath(os.environ["UNCOPY_BIN"])
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "cues.srt").write_text("1\n00:00:00,000 --> 00:00:00,500\nLocal fixture\n", encoding="utf-8")
            (root / "attachment.txt").write_text("generated test file", encoding="utf-8")
            for name, tone, extra in (("a.mkv", 880, True), ("b.mkv", 990, False)):
                cmd = ["ffmpeg", "-nostdin", "-v", "error", "-f", "lavfi", "-i", "testsrc2=s=64x64:r=8:d=1",
                       "-f", "lavfi", "-i", "sine=f=440:r=8000:d=1", "-f", "lavfi", "-i", f"sine=f={tone}:r=8000:d=1"]
                if extra:
                    cmd += ["-i", "cues.srt"]
                cmd += ["-map", "0:v", "-map", "1:a", "-map", "2:a", "-c:v", "ffv1", "-c:a", "pcm_s16le"]
                if extra:
                    cmd += ["-map", "1:a", "-map", "3:s", "-c:s", "srt", "-attach", "attachment.txt",
                            "-metadata:s:t:0", "mimetype=text/plain"]
                subprocess.run([*cmd, name], cwd=root, check=True, capture_output=True)
            for i, (src, dst, limit) in enumerate([("a.mkv","b.mkv","4"),("b.mkv","a.mkv","4"),("a.mkv","b.mkv","1")]):
                report = root / f"report{i}.json"
                run = subprocess.run([binary, "analyze-pair", src, dst, "--tracks", "--audio-tracks", limit,
                                      "--json-report", str(report)], cwd=root, capture_output=True)
                # CLI exports the incomplete report and returns failure for budget skips.
                self.assertEqual(run.returncode, 1 if limit == "1" else 0, run.stdout + run.stderr)
                script = Path(__file__).with_name("pair_retention.py")
                r = json.loads(subprocess.check_output([sys.executable, str(script), str(report), "--json"]))
                findings = {Path(r["source_snapshots"][d["reviewed_against_retained"]]["path"]).name: d
                            for d in r["directions"]}
                a, b = findings["a.mkv"], findings["b.mkv"]
                groups = {g["role"]: g for g in a["role_slots"]}
                for role in ("audio", "subtitle", "attachment"):
                    self.assertEqual(groups[role]["minimum_without_separate_reported_role_slot"], 1)
                self.assertEqual(groups["video"]["minimum_without_separate_reported_role_slot"], 0)
                for d, n, short in ((a,3,2), (b,2,1)):
                    c = d["audio_pairing"]
                    self.assertEqual(c["source_tracks"], n)
                    self.assertEqual(c["known_sample_pairs"], 1)
                    self.assertEqual(c["at_least_without_distinct_sample_pair"], short if limit=="4" else n-2)
                    self.assertEqual(c["status"], "reported_profile" if limit=="4" else "incomplete")
                if limit=="4":
                    self.assertEqual([t["status"] for t in a["audio_pairing"]["source_details"]],
                                     ["equal_samples", "no_equal_samples_reported", "equal_samples"])
                    self.assertEqual(b["audio_pairing"]["source_details"][0]["status"], "equal_samples")
                    self.assertEqual(len(b["audio_pairing"]["source_details"][0]["counterparts"]), 2)


if __name__ == "__main__":
    unittest.main()
