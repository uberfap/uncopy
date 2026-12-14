"""Profile comparison controls. No GPU or media required."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

import decoder_benchmark as benchmark


class DecoderBenchmark(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.root = Path(directory.name)
        self.files = [self.root / name for name in ("left.mp4", "right.mp4")]
        for path in self.files:
            path.touch()
        self.args = ["--uncopy", __file__, "--output-dir", str(self.root),
                     "--profiles", "cuda", "software", "--warm", *map(str, self.files)]

    def fake(self, exe, files, directory, profile, jobs, phase):
        metrics = dict(discovered_files=2, decoder_processes=0, decoded_samples=0, matching=[])
        hardware, scale_first, threads = benchmark.profile_settings(profile)
        row = dict(profile=profile, jobs=jobs, phase=phase, analyzed=2, issues=0,
                   exit_code=0, partial_videos=0, metrics=metrics, requested_profile=hardware,
                   requested_scale_first=scale_first, requested_decoder_threads=threads,
                   wall_seconds=4, decode_seconds=3)
        report = dict(visual_evidence_only=True, schema_version=1, uncopy_version="fixture",
                      metrics=metrics, matches=[], issues=[], videos=[], timeline_recovered=[],
                      partial_videos=[], sampling_hz=8, suppressed_lookups=0, suppressed_rate_groups=0)
        return row, report

    def rows(self):
        return json.loads(next(self.root.glob("decoder-*/summary.json")).read_text())["runs"]

    def test_comparisons_are_order_independent_and_report_drift(self):
        def changed(*args):
            row, report = self.fake(*args)
            if row["profile"] == "cuda":
                report["matches"].append({"left": "a", "right": "b"})
            return row, report

        with patch.object(benchmark, "run", changed):
            self.assertEqual(benchmark.main(self.args), 1)
        rows = self.rows()
        self.assertEqual(rows[0]["profile"], "software")
        self.assertFalse(rows[2]["software_comparison"]["evidence_equal"])
        self.assertTrue(rows[3]["cold_comparison"]["evidence_equal"])

    def test_redecode_is_not_a_warm_hit(self):
        def decoded(*args):
            row, report = self.fake(*args)
            row["metrics"]["decoder_processes"] = 1
            return row, report

        with patch.object(benchmark, "run", decoded):
            self.assertEqual(benchmark.main(self.args), 1)
        self.assertFalse(self.rows()[1]["zero_decode"])

    def test_cold_results_survive_interruption(self):
        def interrupted(*args):
            if args[-1] == "warm":
                raise KeyboardInterrupt
            return self.fake(*args)

        with patch.object(benchmark, "run", interrupted), self.assertRaises(KeyboardInterrupt):
            benchmark.main(self.args)
        self.assertEqual([r["phase"] for r in self.rows()], ["cold"])

    def test_incomplete_cold_pass_is_not_reused(self):
        def partial(*args):
            row, report = self.fake(*args)
            row["partial_videos"] = 1
            return row, report

        with patch.object(benchmark, "run", partial):
            self.assertEqual(benchmark.main(self.args), 1)
        self.assertEqual([r["phase"] for r in self.rows()], ["cold", "cold"])

    def test_strict_profiles_reject_a_software_restart(self):
        row, report = self.fake(None, None, None, "cuda", 2, "cold")
        report["decoder"] = {"hardware_requested": "cuda", "software_fallbacks": [{}]}
        report["metrics"].update(decoded_samples=400, stages=[
            {"stage": "Load/decode fingerprints", "seconds": 2}])
        report["issues"] = [{"error": "No decoder surfaces left"}]
        row.update(benchmark.summarize(report))
        self.assertEqual(row["sampled_fps"], 200)
        self.assertEqual(row["surface_errors"], 1)
        self.assertFalse(benchmark.check_run(row, report, self.files))
        self.assertIn("unexpected decoder profile or fallback", row["problems"])

    def test_scale_first_profile_requires_explicit_report_metadata(self):
        row, report = self.fake(None, None, None, "software-scale-first", 2, "cold")
        self.assertTrue(benchmark.check_run(row, report, self.files))
        row["requested_scale_first"] = False
        self.assertFalse(benchmark.check_run(row, report, self.files))

    def test_reference_uses_independent_caches_and_exact_evidence(self):
        reference = self.root / "reference.exe"
        reference.write_bytes(b"reference")
        args = ["--uncopy", __file__, "--reference", str(reference),
                "--output-dir", str(self.root), "--profiles", "software",
                "--warm", *map(str, self.files)]
        directories = set()

        def run(exe, files, directory, profile, jobs, phase):
            directories.add(directory)
            row, report = self.fake(exe, files, directory, profile, jobs, phase)
            if exe == reference:
                row["wall_seconds"] = 8
                row["decode_seconds"] = 6
            return row, report

        with patch.object(benchmark, "run", run):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        self.assertEqual(len(directories), 2)
        self.assertEqual([r["build_role"] for r in rows],
                         ["reference", "reference", "candidate", "candidate"])
        self.assertTrue(rows[2]["reference_comparison"]["evidence_equal"])
        self.assertEqual(rows[2]["reference_wall_speedup"], 2)
        self.assertEqual(rows[2]["reference_decode_speedup"], 2)
        self.assertTrue(rows[3]["reference_comparison"]["evidence_equal"])

    def test_threaded_candidate_compares_to_reference_single_thread(self):
        reference = self.root / "reference.exe"
        reference.touch()
        args = ["--uncopy", __file__, "--reference", str(reference),
                "--output-dir", str(self.root), "--profiles", "software-threads4",
                "--warm", *map(str, self.files)]
        with patch.object(benchmark, "run", self.fake):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        self.assertEqual([r["profile"] for r in rows],
                         ["software", "software", "software-threads4", "software-threads4"])
        self.assertTrue(all(r["comparison_profile"] == "software-threads4" for r in rows))
        self.assertTrue(rows[2]["reference_comparison"]["evidence_equal"])
        row, report = self.fake(None, None, None, "software-threads4", 2, "cold")
        row["requested_decoder_threads"] = 1
        self.assertFalse(benchmark.check_run(row, report, self.files))

    def test_selected_cuda_candidate_compares_to_reference_thumbnail(self):
        reference = self.root / "reference.exe"
        reference.touch()
        args = ["--uncopy", __file__, "--reference", str(reference),
                "--output-dir", str(self.root), "--profiles", "cuda-thumbnail-selected",
                "--", *map(str, self.files)]
        with patch.object(benchmark, "run", self.fake):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        self.assertEqual([r["profile"] for r in rows],
                         ["cuda-thumbnail", "cuda-thumbnail-selected"])
        self.assertTrue(rows[1]["reference_comparison"]["evidence_equal"])

    def test_reference_evidence_drift_is_not_a_validated_speedup(self):
        reference = self.root / "reference.exe"
        reference.touch()
        args = ["--uncopy", __file__, "--reference", str(reference),
                "--output-dir", str(self.root), "--profiles", "software",
                "--", *map(str, self.files)]

        def run(exe, files, directory, profile, jobs, phase):
            row, report = self.fake(exe, files, directory, profile, jobs, phase)
            if exe == reference:
                report["matches"].append({"left": "a", "right": "b"})
            return row, report

        with patch.object(benchmark, "run", run):
            self.assertEqual(benchmark.main(args), 1)
        row = self.rows()[1]
        self.assertFalse(row["reference_comparison"]["evidence_equal"])
        self.assertNotIn("reference_wall_speedup", row)

    def test_mutated_subset_stops_the_comparison(self):
        def changed(*args):
            result = self.fake(*args)
            self.files[0].write_bytes(b"changed")
            return result
        with patch.object(benchmark, "run", changed), self.assertRaises(SystemExit):
            benchmark.main(self.args)

    def test_streaming_repetitions_require_usable_pairs_and_isolated_caches(self):
        reference = self.root / "beta2"
        reference.touch()
        dirs = set()

        def run(exe, files, directory, profile, jobs, phase):
            dirs.add(directory)
            row, report = self.fake(exe, files, directory, profile, jobs, phase)
            row["requested_stream_grids"] = exe != reference
            row["grid_spool_bytes"] = 0 if phase == "warm" or exe != reference else 100
            row["wall_seconds"] = 4 if exe == reference else 2
            return row, report

        args = ["--uncopy", __file__, "--reference", str(reference),
                "--output-dir", str(self.root), "--profiles", "software-stream-threads4",
                "--repeat", "2", "--warm", "--", *map(str, self.files)]
        with patch.object(benchmark, "run", run):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        self.assertEqual(len(rows), 8)
        self.assertEqual(len(dirs), 4)
        self.assertEqual([r["trial"] for r in rows], [1]*4 + [2]*4)
        self.assertEqual(rows[0]["profile"], "software")
        cold, warm = benchmark.aggregates(rows, 2)
        self.assertEqual(cold["wall_speedup"], 2)
        self.assertNotIn("decode_speedup", warm)
        self.assertEqual(cold["candidate"]["grid_spool_bytes"]["median"], 0)
        self.assertNotIn("wall_speedup", benchmark.aggregates(rows[:4], 2)[0])
        rows[6]["problems"].append("different evidence")
        self.assertNotIn("wall_speedup", benchmark.aggregates(rows, 2)[0])

    def test_generated_inputs_exclude_private_files(self):
        with self.assertRaises(SystemExit):
            benchmark.main(["--generated", *self.args])

    def test_localization_separates_repetitions_from_the_planted_offsets(self):
        def match(a, b, delta):
            return dict(left=a, right=b, aligned_positions=[[0, delta], [4, delta + 4]])
        result = benchmark.localization(dict(matches=[
            match("turn.mp4", "source.mp4", 11.4), match("source.mp4", "padded.mkv", 0),
            match("turn.mp4", "padded.mkv", 3), match("source.mp4", "turn.mp4", 3),
            match("bars.mp4", "source.mp4", 0)]))
        self.assertEqual(result["missed"], [])
        self.assertEqual(result["off_target_records"], 2)
        self.assertEqual(result["static_negative_records"], 1)

    def test_optional_resources_are_checkpointed_without_changing_evidence_gate(self):
        def run(*args, resources=False):
            self.assertTrue(resources)
            row, report = self.fake(*args)
            row["resources"] = {"host": {"status": "psutil_unavailable"}}
            return row, report

        with patch.object(benchmark, "run", run):
            self.assertEqual(benchmark.main(["--resources", *self.args]), 0)
        self.assertTrue(all(r["resources"]["host"]["status"] == "psutil_unavailable"
                            for r in self.rows()))

    def test_counterbalanced_matrix_preserves_initial_software_reference(self):
        args = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "cuda", "software", "--jobs", "1", "2",
                "--repeat", "3", "--counterbalance", "--", *map(str, self.files)]
        with patch.object(benchmark, "run", self.fake):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        order = [(r["profile"], r["jobs"]) for r in rows]
        forward = [("software", 1), ("software", 2), ("cuda", 1), ("cuda", 2)]
        self.assertEqual(order, forward + list(reversed(forward)) + forward)
        self.assertTrue(all(r["software_comparison"]["evidence_equal"] for r in rows))

    def test_explicit_worker_profiles_and_reference_mapping(self):
        self.assertEqual(benchmark.extra_worker_flags("software-decode2"),
                         ["--decode-jobs", "2"])
        self.assertEqual(benchmark.reference_profile("software-decode2"), "software")
        self.assertEqual(benchmark.reference_profile("mixed-cuda2-software2"), "software")
        self.assertEqual(benchmark.extra_worker_flags("mixed-cuda2-software2-qsv2"),
                         ["--decode-jobs", "2", "--software-decode-jobs", "2",
                          "--qsv-decode-jobs", "2"])
        row, report = self.fake(None, None, None, "software-decode2", 4, "cold")
        row["requested_decode_jobs"] = 2
        self.assertTrue(benchmark.check_run(row, report, self.files))
        row["requested_decode_jobs"] = 4
        self.assertFalse(benchmark.check_run(row, report, self.files))

    def test_mixed_metadata_rejects_missing_lane_duplicate_paths_and_split_identity(self):
        profile = "mixed-cuda2-software2"
        row, report = self.fake(None, None, None, profile, 4, "cold")
        row.update(requested_profile="mixed", requested_decode_jobs=4,
                   requested_lanes=benchmark.expected_lanes(profile))
        report["videos"] = [{"path": "a", "source_blake3": "a" * 64},
                            {"path": "b", "source_blake3": "b" * 64}]
        report["decoder"] = {"assignments": [
            {"path": "a", "hardware_requested": "cuda"},
            {"path": "b", "hardware_requested": "software"}]}
        self.assertTrue(benchmark.check_run(row, report, self.files))
        self.assertEqual(row["assigned_profiles"], {"cuda": 1, "software": 1})
        report["videos"][1]["source_blake3"] = "a" * 64
        self.assertFalse(benchmark.check_run(row, report, self.files))
        report["videos"][1]["source_blake3"] = "b" * 64
        report["decoder"]["assignments"][1]["hardware_requested"] = "cuda"
        self.assertFalse(benchmark.check_run(row, report, self.files))
        report["decoder"]["assignments"][1]["path"] = "a"
        self.assertFalse(benchmark.check_run(row, report, self.files))

    def test_mixed_profile_requires_ordinary_software_baseline(self):
        with self.assertRaises(SystemExit):
            benchmark.main(["--uncopy", __file__, "--output-dir", str(self.root),
                            "--profiles", "mixed-cuda2-software2", "--", *map(str, self.files)])

    def test_mixed_assignment_drift_invalidates_warm_pass(self):
        profile = "mixed-cuda2-software2"
        def run(exe, files, directory, actual, jobs, phase):
            row, report = self.fake(exe, files, directory, actual, jobs, phase)
            report["videos"] = [{"path": "a", "source_blake3": "a" * 64},
                                {"path": "b", "source_blake3": "b" * 64}]
            if actual == profile:
                row.update(requested_profile="mixed", requested_decode_jobs=4,
                           requested_lanes=benchmark.expected_lanes(profile))
                backends = ["cuda", "software"] if phase == "cold" else ["software", "cuda"]
                report["decoder"] = {"assignments": [
                    {"path": path, "hardware_requested": hardware}
                    for path, hardware in zip(("a", "b"), backends)]}
            return row, report
        args = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "software", profile, "--warm", *map(str, self.files)]
        with patch.object(benchmark, "run", run):
            self.assertEqual(benchmark.main(args), 1)
        self.assertIn("mixed lane assignments changed on warm pass", self.rows()[-1]["problems"])
