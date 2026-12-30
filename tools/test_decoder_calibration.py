"""Adversarial calibration controls: no media or hardware required."""
import copy
import unittest

from decoder_benchmark import profile_settings
from decoder_calibration import recommend


def fixture(profiles=("software", "software-threads4"), workers=(2,), warm=True, reference=False):
    p = dict(repeats=3, profiles=list(profiles), workers=list(workers),
             executables_sha256={"candidate": "a" * 64},
             inputs=[dict(sha256="b" * 64, bytes=42), dict(sha256="c" * 64, bytes=21)],
             generated_controls=True, sampling="dense", warm=warm)
    if reference:
        p["executables_sha256"]["reference"] = "d" * 64
    def comparison():
        return dict(evidence_equal=True, diagnostic_changes={}, invariant_counter_changes=[])

    rows = []
    for profile in profiles:
        for jobs in workers:
            for trial in range(1, 4):
                for phase in ("cold", "warm") if warm else ("cold",):
                    for role in p["executables_sha256"]:
                        actual = profile
                        if role == "reference":
                            actual = profile.partition("-threads")[0].removesuffix("-stream")
                            if actual == "cuda-thumbnail-selected":
                                actual = "cuda-thumbnail"
                        hardware, scale, threads = profile_settings(actual)
                        rows.append(dict(profile=actual, comparison_profile=profile, jobs=jobs,
                                         trial=trial, phase=phase, build_role=role,
                                         executable_sha256=p["executables_sha256"][role],
                                         requested_profile=hardware, requested_scale_first=scale,
                                         requested_decoder_threads=threads,
                                         requested_stream_grids="-stream" in actual,
                                         fingerprint_payload_sha256=["e" * 64, "f" * 64],
                                         localization=dict(located=["padded", "turn"], missed=[],
                                                           static_negative_records=0),
                                         problems=[], exit_code=0, issues=0, partial_videos=0,
                                         software_fallbacks=0, analyzed=2,
                                         metrics=dict(discovered_files=2, jobs=jobs, decode_jobs=jobs,
                                                      decoded_samples=120 if phase == "cold" else 0,
                                                      decoder_processes=2 if phase == "cold" else 0),
                                         zero_decode=phase == "warm",
                                         wall_seconds=(10 if profile == "software" else 5) + trial * 0.1
                                         if phase == "cold" else 0.5,
                                         decode_seconds=4 if phase == "cold" else 0,
                                         software_comparison=comparison(),
                                         cold_comparison=comparison(),
                                         reference_comparison=comparison()))
    return dict(schema_version=1, provenance=p, runs=rows)


class CalibrationTests(unittest.TestCase):
    def run_fixture(self, data=None, budget=8, jobs=2):
        return recommend(fixture() if data is None else data, budget, jobs)

    def test_clear_repeated_gain(self):
        r = self.run_fixture()
        self.assertEqual(r["status"], "measured_improvement")
        self.assertEqual(r["recommendation"]["flags"],
                         ["--jobs", "2", "--hwaccel", "software", "--decoder-threads", "4"])
        self.assertGreater(r["recommendation"]["median_speedup"], 1.9)

    def test_rejects_missing_incomplete_or_drifting_payloads(self):
        for value in (None, [], ["e" * 64], ["malformed", "f" * 64]):
            data = fixture()
            data["runs"][0]["fingerprint_payload_sha256"] = value
            self.assertEqual(self.run_fixture(data)["status"], "invalid_baseline")
        for role in ("candidate", "reference"):
            for phase in ("cold", "warm"):
                data = fixture(reference=True)
                row = next(r for r in data["runs"] if r["build_role"] == role
                           and r["comparison_profile"] == "software-threads4" and r["phase"] == phase)
                row["fingerprint_payload_sha256"][0] = "0" * 64
                self.assertEqual(self.run_fixture(data)["status"], "retain_baseline")

    def test_generated_positives_and_invariants_are_required(self):
        for section, key, value in (("metrics", "jobs", 1),
                                    ("metrics", "decode_jobs", 8),
                                    ("localization", "missed", ["turn"]),
                                    ("localization", "static_negative_records", 1),
                                    ("software_comparison", "diagnostic_changes", {"issues": 1}),
                                    ("software_comparison", "invariant_counter_changes", [1])):
            data = fixture()
            data["runs"][0][section][key] = value
            self.assertEqual(self.run_fixture(data)["status"], "invalid_baseline")

    def test_cold_requires_real_process_and_integer_sample_count(self):
        for key, value in (("decoder_processes", 0), ("decoder_processes", True),
                           ("decoded_samples", 100.5), ("decoded_samples", True)):
            data = fixture()
            target = next(row for row in data["runs"]
                          if row["profile"] == "software-threads4" and row["phase"] == "cold")
            target["metrics"][key] = value
            self.assertEqual(self.run_fixture(data)["status"], "retain_baseline", key)

    def test_warm_spool_or_worker_time_cannot_be_zero_decode(self):
        for section, key, value in (("row", "grid_spool_bytes", 1),
                                    ("metrics", "grid_spool_bytes", 1),
                                    ("row", "decoder_worker_seconds", 0.1),
                                    ("metrics", "fingerprint_worker_seconds", 0.1),
                                    ("metrics", "decoded_samples", False)):
            data = fixture()
            target = next(row for row in data["runs"]
                          if row["profile"] == "software-threads4" and row["phase"] == "warm")
            (target if section == "row" else target["metrics"])[key] = value
            self.assertEqual(self.run_fixture(data)["status"], "retain_baseline", key)

    def test_nonintegral_or_boolean_scanner_counters_reject_baseline(self):
        for key, value in (("exit_code", False), ("software_fallbacks", 0.0),
                           ("requested_decoder_threads", True), ("analyzed", 2.0)):
            data = fixture()
            data["runs"][0][key] = value
            self.assertEqual(self.run_fixture(data)["status"], "invalid_baseline", key)

    def test_slow_or_noisy_profile_retains_baseline(self):
        for elapsed in (12, 10.1, 9.5):
            data = fixture()
            for row in data["runs"]:
                if row["profile"] != "software" and row["phase"] == "cold":
                    row["wall_seconds"] = elapsed if row["trial"] == 3 else 5
            self.assertEqual(self.run_fixture(data)["status"], "retain_baseline")

    def test_hardware_scale_first_and_oversubscription_are_diagnostic_only(self):
        data = fixture(("software", "software-threads4", "cuda", "software-scale-first"))
        result = self.run_fixture(data, budget=4)
        self.assertEqual(result["status"], "retain_baseline")
        self.assertEqual(sum(r["eligible"] for r in result["comparisons"]), 1)

    def test_mixed_profiles_report_requested_input_threads_without_recommending(self):
        cuda_cpu = "cuda-planar-mixed-stream"
        cuda_cpu_qsv = "cuda-planar-mixed-qsv-stream"
        data = fixture(("software", cuda_cpu, cuda_cpu_qsv), workers=(3, 4))
        result = self.run_fixture(data, budget=16, jobs=3)
        self.assertEqual(result["status"], "retain_baseline")
        self.assertEqual(result["recommendation"]["profile"], "software")
        comparisons = {(row["profile"], row["jobs"]): row for row in result["comparisons"]}
        self.assertEqual(comparisons["software", 3]["requested_input_threads"], 3)
        for profile, jobs, threads in ((cuda_cpu, 3, 9), (cuda_cpu, 4, 13),
                                        (cuda_cpu_qsv, 3, 6), (cuda_cpu_qsv, 4, 10)):
            with self.subTest(profile=profile, jobs=jobs):
                row = comparisons[profile, jobs]
                self.assertEqual(row["requested_input_threads"], threads)
                self.assertFalse(row["eligible"])
                self.assertEqual(row["reason"], "hardware execution unverified; diagnostic only")

    def test_warm_failure_and_evidence_drift_reject_candidate(self):
        for phase, key in (("warm", "cold_comparison"), ("cold", "software_comparison")):
            data = fixture()
            row = next(r for r in data["runs"] if r["profile"] != "software" and r["phase"] == phase)
            row[key]["evidence_equal"] = False
            self.assertEqual(self.run_fixture(data)["status"], "retain_baseline")

    def test_partial_summary_and_failed_baseline(self):
        data = fixture()
        data["runs"].pop()
        self.assertEqual(self.run_fixture(data)["status"], "retain_baseline")
        data["runs"][0]["problems"] = ["incomplete decode"]
        result = self.run_fixture(data)
        self.assertEqual(result["status"], "invalid_baseline")
        self.assertIsNone(result["recommendation"])

    def test_rejects_mismatched_build_and_reference_evidence(self):
        data = fixture(reference=True)
        for key in ("executable_sha256", "reference_comparison"):
            test = copy.deepcopy(data)
            row = next(r for r in test["runs"] if r["build_role"] == "candidate"
                       and r["comparison_profile"] == "software-threads4")
            row[key] = "wrong" if key == "executable_sha256" else {"evidence_equal": False}
            self.assertEqual(self.run_fixture(test)["status"], "retain_baseline")

    def test_reference_pass_missing_rejects_profile(self):
        data = fixture(reference=True)
        data["runs"] = [r for r in data["runs"] if not (
            r["build_role"] == "reference" and r["comparison_profile"] == "software-threads4"
            and r["trial"] == 2)]
        self.assertEqual(self.run_fixture(data)["status"], "retain_baseline")

    def test_invalid_provenance_and_duplicate_rows(self):
        data = fixture()
        data["runs"].append(data["runs"][0])
        with self.assertRaises(ValueError):
            self.run_fixture(data)
        data = fixture()
        data["provenance"]["repeats"] = 1
        with self.assertRaises(ValueError):
            self.run_fixture(data)

    def test_stream_flag_and_tie_break(self):
        data = fixture(("software", "software-threads4", "software-stream-threads2"))
        r = self.run_fixture(data)
        self.assertEqual(r["recommendation"]["profile"], "software-stream-threads2")
        self.assertIn("--stream-grids", r["recommendation"]["flags"])


    def test_planned_budget_excludes_unmeasured_pairs_not_failed_passes(self):
        data = fixture(workers=(2, 4))
        data["provenance"]["cpu_thread_budget"] = 8
        omitted = [r for r in data["runs"] if r["profile"] == "software-threads4" and r["jobs"] == 4]
        data["runs"] = [r for r in data["runs"] if r not in omitted]
        result = self.run_fixture(data)
        skipped = next(c for c in result["comparisons"]
                       if c["profile"] == "software-threads4" and c["jobs"] == 4)
        self.assertIn("not measured", skipped["reason"])
        self.assertFalse(skipped["eligible"])
        self.assertEqual(result["status"], "measured_improvement")
        self.assertEqual(result["recommendation"]["jobs"], 2)
        data["runs"].append(omitted[0])
        with self.assertRaises(ValueError):
            self.run_fixture(data)

    def test_exact_tie_at_zero_minimum_gain_retains_baseline(self):
        data = fixture()
        for row in data["runs"]:
            if row["phase"] == "cold":
                row["wall_seconds"] = 10
        self.assertEqual(recommend(data, 8, 2, 0)["status"], "retain_baseline")
