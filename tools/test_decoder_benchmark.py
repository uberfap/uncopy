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
            path.write_bytes(path.name.encode())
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

    def mixed_fake(self, exe, files, directory, profile, jobs, phase):
        row, report = self.fake(exe, files, directory, profile, jobs, phase)
        row["requested_stream_grids"] = "-stream" in profile
        row["fingerprint_payload_sha256"] = ["a", "b"]
        report["videos"] = [{"path": str(path)} for path in files]
        lanes = benchmark.mixed_settings(profile, jobs)
        if lanes:
            report["decoder"] = dict(
                lanes=lanes, admission_probes=len(files) if phase == "cold" else 0,
                software_only=[],
                assignments=[dict(path=str(path),
                                  hardware_requested=lane["hardware_requested"],
                                  decoder_threads=lane["decoder_threads"])
                             for path, lane in zip(files, lanes)])
            row["metrics"]["decode_jobs"] = jobs
            self.fake_lane_work(row, report)
        return row, report

    def fake_lane_work(self, row, report):
        decoder = report["decoder"]
        work = []
        for lane in decoder["lanes"]:
            hardware = lane["hardware_requested"]
            count = sum(item["hardware_requested"] == hardware for item in decoder["assignments"])
            fresh = count if row["phase"] == "cold" else 0
            work.append(dict(hardware_requested=hardware, fresh_attempts=fresh,
                             completed_sources=fresh, cache_hits=count - fresh,
                             completed_source_seconds=6.0 * fresh,
                             completed_worker_seconds=2.0 * fresh))
        decoder["lane_work"] = work

    def test_mixed_profiles_require_reference_and_sufficient_budget(self):
        self.assertEqual(benchmark.profile_settings("cuda-planar-mixed-stream"),
                         ("mixed", False, 1))
        self.assertEqual([lane["workers"] for lane in
                          benchmark.mixed_settings("cuda-planar-mixed-qsv-stream", 4)],
                         [1, 2, 1])
        for extra in (["--profiles", "cuda-planar-mixed-stream"],
                      ["--profiles", "software", "cuda-planar-mixed-qsv-stream",
                       "--jobs", "2"]):
            with self.assertRaises(SystemExit):
                benchmark.main(["--uncopy", __file__, "--output-dir", str(self.root),
                                *extra, "--", *map(str, self.files)])

    def test_mixed_profile_requires_all_lanes_and_stable_exact_payloads(self):
        args = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "software", "cuda-planar-mixed-stream",
                "--jobs", "2", "--warm", *map(str, self.files)]
        with patch.object(benchmark, "run", self.mixed_fake):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        self.assertEqual(rows[2]["lane_counts"], {"cuda-planar": 1, "software": 1})
        self.assertEqual(rows[3]["admission_probes"], 0)
        self.assertEqual(rows[2]["lane_source_seconds_per_worker_second"],
                         {"cuda-planar": 3.0, "software": 3.0})
        for failure in ("unassigned", "payload", "warm_assignment", "bad_admission",
                        "warm_admission", "warm_reprobe", "bad_lane_work"):
            with self.subTest(failure=failure):
                def faulty(*arguments):
                    row, report = self.mixed_fake(*arguments)
                    if "-mixed-" in row["profile"]:
                        if failure == "unassigned":
                            report["decoder"]["assignments"].pop()
                        elif failure == "payload":
                            row["fingerprint_payload_sha256"] = ["a", "changed"]
                        elif failure == "bad_lane_work":
                            report["decoder"]["lane_work"][0]["completed_worker_seconds"] = -1.0
                        elif failure == "bad_admission":
                            report["decoder"]["software_only"] = [
                                dict(path=str(self.files[0]), reason="unsupported_planar_metadata")]
                        elif row["phase"] == "warm":
                            if failure == "warm_admission":
                                report["decoder"]["software_only"] = [
                                    dict(path=str(self.files[1]), reason="unsupported_planar_metadata")]
                            elif failure == "warm_reprobe":
                                report["decoder"]["admission_probes"] = len(self.files)
                            else:
                                report["decoder"]["assignments"].reverse()
                    return row, report
                with patch.object(benchmark, "run", faulty):
                    self.assertEqual(benchmark.main(args), 1)

    def test_weighted_mixed_runs_record_weights_and_allow_idle_lanes(self):
        base = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "software", "cuda-planar-mixed-stream",
                "--jobs", "2", "--warm"]
        args = [*base, "--mixed-lane-weights", "1,3,1", *map(str, self.files)]

        def weighted(*arguments, lane_weights=None):
            row, report = self.mixed_fake(*arguments)
            if "-mixed-" in row["profile"]:
                self.assertEqual(lane_weights, [1, 3, 1])
                report["decoder"]["lane_weights"] = lane_weights
                report["decoder"]["assignments"][0].update(
                    hardware_requested="software", decoder_threads=4)
                self.fake_lane_work(row, report)
            else:
                self.assertIsNone(lane_weights)
            return row, report

        with patch.object(benchmark, "run", weighted):
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        self.assertEqual(rows[2]["requested_lane_weights"], [1, 3, 1])
        self.assertEqual(rows[2]["lane_counts"], {"cuda-planar": 0, "software": 2})
        self.assertEqual(rows[3]["admission_probes"], 0)

        def wrong_weights(*arguments, **kwargs):
            row, report = weighted(*arguments, **kwargs)
            if "-mixed-" in row["profile"]:
                report["decoder"]["lane_weights"] = [1, 1, 1]
            return row, report

        with patch.object(benchmark, "run", wrong_weights):
            self.assertEqual(benchmark.main(args), 1)
        for value in ("0,1,1", "1,2", "1,2,1001", "x,1,1"):
            with self.assertRaises(SystemExit):
                benchmark.main([*base, "--mixed-lane-weights", value,
                                *map(str, self.files)])

    def test_cuda_recovery_exception_requires_exact_payloads_and_no_other_drift(self):
        args = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "software", "cuda-planar-stream",
                "--require-exact-payloads", "--warm", *map(str, self.files)]

        def recovered(*arguments):
            row, report = self.mixed_fake(*arguments)
            if row["profile"] == "cuda-planar-stream":
                report["timeline_recovered"] = [str(self.files[0])]
            return row, report

        with patch.object(benchmark, "run", recovered):
            self.assertEqual(benchmark.main(args), 1)
            self.assertEqual(benchmark.main(["--allow-cuda-recovery-diagnostic", *args]), 0)

        for drift in ("payload", "matches", "unknown_source"):
            with self.subTest(drift=drift):
                def faulty(*arguments):
                    row, report = recovered(*arguments)
                    if row["profile"] == "cuda-planar-stream":
                        if drift == "payload":
                            row["fingerprint_payload_sha256"] = ["a", "changed"]
                        elif drift == "matches":
                            report["matches"].append({"left": "a", "right": "b"})
                        else:
                            report["timeline_recovered"] = ["not a scanned source"]
                    return row, report
                with patch.object(benchmark, "run", faulty):
                    self.assertEqual(benchmark.main(["--allow-cuda-recovery-diagnostic", *args]), 1)

    def test_exact_gate_rejects_complete_single_lane_payload_drift(self):
        args = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "software", "cuda-planar-stream",
                "--require-exact-payloads", "--warm", *map(str, self.files)]
        with patch.object(benchmark, "run", self.mixed_fake):
            self.assertEqual(benchmark.main(args), 0)
        for phase in ("cold", "warm"):
            with self.subTest(phase=phase):
                def faulty(*arguments):
                    row, report = self.mixed_fake(*arguments)
                    if row["profile"] == "cuda-planar-stream" and row["phase"] == phase:
                        row["fingerprint_payload_sha256"] = ["a", "different"]
                    return row, report
                with patch.object(benchmark, "run", faulty):
                    self.assertEqual(benchmark.main(args), 1)
        with patch.object(benchmark, "run", self.fake):
            self.assertEqual(benchmark.main(args), 1)
        with self.assertRaises(SystemExit):
            benchmark.main(["--uncopy", __file__, "--output-dir", str(self.root),
                            "--profiles", "cuda-planar-stream",
                            "--require-exact-payloads", *map(str, self.files)])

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

    def test_planar_profile_requires_compatible_generated_controls(self):
        self.assertEqual(benchmark.profile_settings("cuda-planar"), ("cuda-planar", False, 1))
        self.assertEqual(benchmark.profile_settings("cuda-planar-stream"), ("cuda-planar", False, 1))
        with self.assertRaises(SystemExit):
            benchmark.main(["--planar-fixtures", *self.args])
        with self.assertRaises(SystemExit):
            benchmark.main(["--generated", "--profiles", "cuda-planar", *self.args])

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


    def test_budget_prunes_before_decoding_and_preserves_counterbalance(self):
        args = ["--uncopy", __file__, "--output-dir", str(self.root),
                "--profiles", "software-threads4", "software", "software-threads2",
                "--jobs", "2", "4", "--repeat", "2", "--counterbalance",
                "--cpu-thread-budget", "8", "--", *map(str, self.files)]
        with patch.object(benchmark, "run", side_effect=self.fake) as run:
            self.assertEqual(benchmark.main(args), 0)
        rows = self.rows()
        forward = [("software", 2), ("software", 4), ("software-threads4", 2),
                   ("software-threads2", 2), ("software-threads2", 4)]
        self.assertEqual([(r["profile"], r["jobs"]) for r in rows], forward + list(reversed(forward)))
        self.assertEqual(run.call_count, 10)
        data = json.loads(next(self.root.glob("decoder-*/summary.json")).read_text())
        self.assertEqual(data["provenance"]["cpu_thread_budget"], 8)
        with self.assertRaises(SystemExit):
            benchmark.main([*args[:2], "--output-dir", str(self.root), "--profiles", "software",
                            "--jobs", "4", "--cpu-thread-budget", "2", "--", *map(str, self.files)])

    def test_pinned_media_tool_change_invalidates_pass(self):
        before = {"ffmpeg": {"sha256": "a" * 64}, "ffprobe": {"sha256": "b" * 64}}
        after = {"ffmpeg": {"sha256": "c" * 64}, "ffprobe": {"sha256": "b" * 64}}
        with patch.object(benchmark, "media_tool_identities", side_effect=[before, before, after]):
            with patch.object(benchmark, "run", self.fake), self.assertRaises(SystemExit):
                benchmark.main(["--pin-media-tools", *self.args])
        self.assertFalse(list(self.root.glob("decoder-*/summary.json")))
