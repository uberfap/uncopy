"""Local worker sweep contract controls without actual media scanning."""
import hashlib
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from decoder_benchmark import fingerprint, planned_combinations, summarize
import decoder_worker_sweep as sweep
from test_decoder_calibration import fixture


class DecoderWorkerSweepTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        self.exe = self.root / "uncopy.exe"
        self.exe.write_bytes(b"candidate")
        self.files = [self.root / "left.mp4", self.root / "right.mp4"]
        for p in self.files:
            p.write_bytes(p.name.encode())
        self.expected = sweep.input_identities(self.files)
        self.tools = {"ffmpeg": {"sha256": "a" * 64}, "ffprobe": {"sha256": "b" * 64}}
        self.profiles, self.jobs = sweep.matrix(["software-threads4", "software"], [4, 2], 2, 8)

    def data(self):
        data = fixture(self.profiles, self.jobs)
        p = data["provenance"]
        p.update(executables_sha256={"candidate": fingerprint(self.exe)},
                 media_tool_identities=self.tools, cpu_thread_budget=8,
                 generated_controls=False, counterbalance=True, require_exact_payloads=True,
                 inputs=[{"sha256": fingerprint(path), "bytes": path.stat().st_size} for path in self.files])
        combinations = planned_combinations(self.profiles, self.jobs, 8)
        rows = []
        keys = {(r["trial"], r["comparison_profile"], r["jobs"], r["phase"]): r for r in data["runs"]}
        for trial in range(1, 4):
            for profile, jobs in (list(reversed(combinations)) if trial % 2 == 0 else combinations):
                for phase in ("cold", "warm"):
                    row = keys[trial, profile, jobs, phase]
                    row["executable_sha256"] = fingerprint(self.exe)
                    rows.append(row)
        data["runs"] = rows
        return data

    def run_fake(self, data, code=0, artifact_fault=None):
        def process(command, check):
            self.assertFalse(check)
            self.assertEqual(command[command.index("--") + 1:], list(map(str, self.files)))
            self.assertIn("--warm", command)
            self.assertIn("--require-exact-payloads", command)
            self.assertIn("--counterbalance", command)
            self.assertIn("--pin-media-tools", command)
            self.assertEqual(command[command.index("--cpu-thread-budget") + 1], "8")
            folder = Path(command[command.index("--output-dir") + 1]) / "decoder-fixture"
            folder.mkdir()
            for row in data["runs"]:
                run_dir = folder / f'{row["comparison_profile"]}-j{row["jobs"]}-r{row["trial"]}'
                cache = run_dir / "cache"
                cache.mkdir(parents=True, exist_ok=True)
                payload_values = []
                for i, contents in enumerate((b"one", b"two")):
                    (cache / f"{i}.ucfp").write_bytes(b"UNCPFP01" + bytes(32) + contents + bytes(32))
                    payload_values.append(hashlib.sha256(contents).hexdigest())
                # Preserve a deliberately changed summary digest.
                row["fingerprint_payload_sha256"] = [dict(zip(("e" * 64, "f" * 64), sorted(payload_values))).get(x, x)
                                                     for x in row["fingerprint_payload_sha256"]]
                metrics = row["metrics"]
                metrics.update(matching=[], stages=[{"stage": "Load/decode fingerprints", "seconds": row["decode_seconds"]}])
                report = dict(visual_evidence_only=True, schema_version=1, uncopy_version="fixture",
                              metrics=metrics, matches=[], issues=[], videos=[{"path": str(p)} for p in self.files],
                              timeline_recovered=[], partial_videos=[], sampling_hz=8, suppressed_lookups=0,
                              decoder=dict(hardware_requested=row["requested_profile"],
                                           scale_first=row["requested_scale_first"],
                                           decoder_threads=row["requested_decoder_threads"],
                                           stream_grids=row["requested_stream_grids"]))
                row.update(summarize(report), matches=0)
                relative = Path(run_dir.name) / f'{row["phase"]}.json'
                row["report"] = str(relative)
                (folder / relative).write_text(json.dumps(report), encoding="utf-8")
            if artifact_fault:
                artifact_fault(folder, data)
            (folder / "summary.json").write_text(json.dumps(data), encoding="utf-8")
            return unittest.mock.Mock(returncode=code)

        with patch.object(sweep, "media_tool_identities", return_value=self.tools), \
                patch.object(sweep.subprocess, "run", process):
            result = sweep.main(["--uncopy", str(self.exe), "--output-dir", str(self.root),
                                 "--profiles", "software-threads4", "software", "--jobs", "4", "2",
                                 "--baseline-jobs", "2", "--cpu-budget", "8", "--", *map(str, self.files)])
        reports = list(self.root.glob("worker-sweep-*/recommendation.json"))
        self.assertEqual(len(reports), 1)
        output = json.loads(reports[0].read_text(encoding="utf-8"))
        reports[0].unlink()
        return result, output

    def test_matrix_has_exact_baseline_first_and_limits_requested_threads(self):
        self.assertEqual(self.profiles, ["software", "software-threads4"])
        self.assertEqual(self.jobs, [2, 4])
        self.assertEqual(planned_combinations(self.profiles, self.jobs, 8),
                         [("software", 2), ("software", 4), ("software-threads4", 2)])
        for profiles, jobs, baseline, budget in ((["cuda", "software"], [2], 2, 8),
                                                 (["software"], [2], 2, 8),
                                                 (["software"], [2, 4], 3, 8),
                                                 (["software"], [2, 4], 2, 2)):
            with self.assertRaises(ValueError):
                sweep.matrix(profiles, jobs, baseline, budget)

    def test_reports_advisory_gain_after_complete_exact_sweep(self):
        code, result = self.run_fake(self.data())
        self.assertEqual(code, 0)
        self.assertEqual(result["status"], "measured_improvement")
        self.assertEqual(result["recommendation"]["profile"], "software-threads4")
        self.assertEqual(result["benchmark_summary"], str(Path("decoder-fixture") / "summary.json"))
        self.assertEqual(result["input_identities"], self.data()["provenance"]["inputs"])

    def test_benchmark_failure_never_exports_a_recommendation(self):
        code, result = self.run_fake(self.data(), code=1)
        self.assertEqual(code, 1)
        self.assertEqual(result["status"], "invalid_sweep")
        self.assertIsNone(result["recommendation"])
        self.assertIn("benchmark_summary", result)

    def test_missing_or_drifting_provenance_never_exports_a_recommendation(self):
        for failure in ("pass", "ordering", "binary", "media_tool", "input", "exact", "budget"):
            with self.subTest(failure=failure):
                data = self.data()
                if failure == "pass":
                    data["runs"].pop()
                elif failure == "ordering":
                    data["runs"][0], data["runs"][1] = data["runs"][1], data["runs"][0]
                elif failure == "binary":
                    data["provenance"]["executables_sha256"]["candidate"] = "d" * 64
                elif failure == "media_tool":
                    data["provenance"]["media_tool_identities"] = None
                elif failure == "input":
                    data["provenance"]["inputs"][0]["sha256"] = "c" * 64
                elif failure == "exact":
                    data["provenance"]["require_exact_payloads"] = False
                else:
                    data["provenance"]["cpu_thread_budget"] = 7
                code, result = self.run_fake(data)
                self.assertEqual(code, 1)
                self.assertIsNone(result["recommendation"])

    def test_candidate_evidence_failure_rejects_complete_sweep_even_after_zero_exit(self):
        for phase in ("cold", "warm"):
            data = self.data()
            row = next(r for r in data["runs"] if r["profile"] != "software" and r["phase"] == phase)
            row["fingerprint_payload_sha256"][0] = "d" * 64
            code, result = self.run_fake(data)
            self.assertEqual(code, 1)
            self.assertEqual(result["status"], "invalid_sweep")
            self.assertIsNone(result["recommendation"])

    def test_replay_rejects_artifact_drift_despite_matching_summary_flags(self):
        def modify_report(folder, data, change):
            path = folder / data["runs"][-1]["report"]
            report = json.loads(path.read_text(encoding="utf-8"))
            change(report)
            path.write_text(json.dumps(report), encoding="utf-8")
        for fault in (
            lambda folder, data: (folder / data["runs"][-1]["report"]).unlink(),
            lambda folder, data: data["runs"][-1].update(report=data["runs"][0]["report"]),
            lambda folder, data: modify_report(folder, data, lambda r: r["metrics"].update(decoded_samples=1)),
            lambda folder, data: modify_report(folder, data, lambda r: r.update(withheld_fine_motion_runs=1)),
            lambda folder, data: modify_report(folder, data, lambda r: r["videos"][0].update(path="wrong")),
            lambda folder, data: next((folder / data["runs"][-1]["report"]).parent.glob("cache/*.ucfp")).write_bytes(
                b"UNCPFP01" + bytes(32) + b"bad" + bytes(32)),
        ):
            code, result = self.run_fake(self.data(), artifact_fault=fault)
            self.assertEqual(code, 1)
            self.assertEqual(result["status"], "invalid_sweep")
            self.assertIsNone(result["recommendation"])

    def test_baseline_failure_and_noise_remain_explicit(self):
        data = self.data()
        data["runs"][0]["problems"] = ["bad pass"]
        code, result = self.run_fake(data)
        self.assertEqual(code, 1)
        self.assertEqual(result["status"], "invalid_baseline")
        self.assertIsNone(result["recommendation"])
        data = self.data()
        for row in data["runs"]:
            if row["phase"] == "cold":
                row["wall_seconds"] = 10.0
        code, result = self.run_fake(data)
        self.assertEqual(code, 0)
        self.assertEqual(result["status"], "retain_baseline")

    def test_previous_summary_source_paths_and_identity(self):
        path = self.root / "prior.json"
        path.write_text(json.dumps({"provenance": {"inputs": self.data()["provenance"]["inputs"]}}),
                        encoding="utf-8")
        with patch.object(sweep, "load_inputs", return_value=(self.files, self.files)):
            files, expected = sweep.resolve_inputs([], path, False)
            self.assertEqual(files, self.files)
            self.assertEqual(expected, self.expected)
            self.files[0].write_bytes(b"mutated")
            with self.assertRaises(ValueError):
                sweep.resolve_inputs([], path, False)
        with self.assertRaises(ValueError):
            sweep.resolve_inputs(self.files, path, False)


if __name__ == "__main__":
    unittest.main()
