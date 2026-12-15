"""Unit controls for bounded selection and the beta.4 mixed gate."""
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch

from beta4_decoder_gate import command_for, expected_budget, plan, run_gate, select_inputs, validate
from test_checkpoint_matrix import report as base_report


SETTINGS = dict(jobs=4, cpu_budget="8", seconds=5, checkpoint_min=10,
                batch=4, repeat=1, resources=False)


def measure(name, exe, files, directory, phase, settings):
    cold = phase == "cold"
    budget = name in ("candidate-budget", "candidate-resume")
    workers, threads = expected_budget(8) if budget else (4, 1)
    report = base_report()
    report.update(videos=[{"path": str(path)} for path in files],
                  decoder=dict(hardware_requested="software", decoder_threads=threads,
                               scale_first=False, stream_grids=False, software_fallbacks=[]))
    report["metrics"].update(jobs=4, decode_jobs=workers, discovered_files=len(files),
                             decoder_processes=len(files) if cold else 0,
                             decoded_samples=120 if cold else 0, grid_spool_bytes=100 if cold else 0)
    if name == "candidate-resume":
        report["decoder"].update(checkpoint_seconds=5, checkpoint_batch_windows=4,
                                 checkpoint_auto_min_seconds=10, checkpoint_continuous=True,
                                 checkpoint_sequential=[dict(path=str(files[-1]),
                                                            reason="unsupported_timeline")])
        report["checkpoint"] = dict(hits=0, decodes=3 if cold else 0, writes=3 if cold else 0,
                                    bytes_written=100 if cold else 0,
                                    unpacked_bytes=200 if cold else 0,
                                    replay_bytes=20 if cold else 0,
                                    verification_batches=1 if cold else 0,
                                    source_hashes=5, source_bytes_hashed=500)
    row = dict(exit_code=0, wall_seconds=4 if cold else 0.1, decode_seconds=3 if cold else 0,
               requested_decoder_threads=threads, resources=None)
    return row, report, ["a", "b", "c", "d"]


class Beta4GateTests(unittest.TestCase):
    def fixture(self, root):
        exe, other = root / "exe", root / "reference"
        files = [root / f"{i}.mp4" for i in range(4)]
        for path in (exe, other, *files):
            path.write_bytes(path.name.encode())
        return exe, other, files

    def test_budget_and_command_profiles(self):
        for budget, expected in ((1, (1, 1)), (3, (3, 1)), (7, (3, 2)),
                                 (8, (2, 4)), (20, (4, 4)), (256, (4, 4))):
            self.assertEqual(expected_budget(budget), expected)
        for name, exe in plan(Path("candidate"), Path("reference")):
            command = command_for(name, exe, [Path("media")], Path("run"), "cold", SETTINGS)
            self.assertEqual("--decode-cpu-budget" in command, name.endswith(("budget", "resume")))
            self.assertEqual("--checkpoint-continuous" in command, name.endswith("resume"))
            self.assertNotIn("--fast-cache", command)

    @patch("beta4_decoder_gate.eligible_metadata", side_effect=lambda data, *_: data["eligible"])
    def test_mixed_selection_excludes_duplicate_bytes_and_limits_probes(self, _):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            for name, content in (("a.mp4", b"a"), ("b.mp4", b"a"), ("c.mp4", b"c"),
                                  ("d.mkv", b"d"), ("e.mkv", b"e"), ("z.mkv", b"z")):
                (root / name).write_bytes(content)
            def inspect(path):
                return {"eligible": path.suffix == ".mp4"}, 90, "h264"
            paths, info = select_inputs(root, 4, 30, 300, 65, 60, 5,
                                        inspect=inspect, progress=False)
            self.assertEqual([p.name for p in paths], ["a.mp4", "c.mp4", "d.mkv", "e.mkv"])
            self.assertEqual(info["prefilter_admitted"], 2)
            self.assertEqual(info["probes"], 5)
            self.assertEqual(info["duration_seconds"], 360)
            with self.assertRaises(ValueError):
                select_inputs(root, 4, 30, 300, 65, 60, 4, inspect=inspect, progress=False)

    @patch("beta4_decoder_gate.eligible_metadata", side_effect=lambda data, *_: data["eligible"])
    def test_explicit_exclusion_replaces_failed_input_without_probing_it(self, _):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            names = ("a.mp4", "b.mp4", "c.mp4", "d.mkv", "e.mkv")
            for name in names:
                (root / name).write_bytes(name.encode())
            bad = root / "a.mp4"

            def inspect(path):
                self.assertNotEqual(path, bad)
                return {"eligible": path.suffix == ".mp4"}, 90, "h264"

            paths, info = select_inputs(root, 4, 30, 300, 65, 60, 4,
                                        inspect=inspect, progress=False, excluded=[bad])
            self.assertEqual([p.name for p in paths], list(names[1:]))
            self.assertEqual(info["explicit_exclusions"], 1)
            self.assertEqual(info["excluded_encountered"], 1)
            self.assertEqual(info["probes"], 4)
            self.assertNotIn(str(bad), json.dumps(info))
            with self.assertRaises(ValueError):
                select_inputs(root, 4, 30, 300, 65, 60, 4,
                              inspect=inspect, progress=False, excluded=[root])

    def test_mixed_launch_validation_accounts_for_timeline_retry(self):
        files = [Path(f"{i}.mp4") for i in range(4)]
        row, report, _ = measure("candidate-resume", Path("exe"), files,
                                 Path("run"), "cold", SETTINGS)
        report["timeline_recovered"] = [dict(path=str(files[-1]))]
        report["metrics"]["decoder_processes"] = 5
        self.assertEqual(validate("candidate-resume", "cold", report, row, 4,
                                  SETTINGS, False), [])
        report["metrics"]["decoder_processes"] = 6
        self.assertIn("unexpected mixed decode session count",
                      validate("candidate-resume", "cold", report, row, 4, SETTINGS, False))

    @patch("beta4_decoder_gate.tool_version", return_value="fixture")
    def test_failed_native_report_retains_counts_not_paths_or_messages(self, _):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            exe, _, files = self.fixture(root)

            def failed(*args):
                row, report, payload = measure(*args)
                row["exit_code"] = 1
                report["videos"].pop()
                report["issues"] = [{"path": str(files[-1]), "error": "private diagnostic"}]
                payload.pop()
                return row, report, payload

            result = run_gate(root, files, plan(exe), SETTINGS, {}, False, failed)
            self.assertFalse(result["valid"])
            self.assertEqual(len(result["rows"]), 1)
            row = result["rows"][0]
            self.assertEqual(row["discovered_files"], 4)
            self.assertEqual(row["analyzed_files"], 3)
            self.assertEqual(row["issue_count"], 1)
            self.assertEqual(row["partial_count"], 0)
            self.assertEqual(row["payload_count"], 3)
            self.assertNotIn(str(files[-1]), json.dumps(result))
            self.assertNotIn("private diagnostic", json.dumps(result))
            self.assertNotIn("aggregates", result)

    @patch("beta4_decoder_gate.tool_version", return_value="fixture")
    def test_complete_repeated_gate(self, _):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            exe, reference, files = self.fixture(root)
            result = run_gate(root, files, plan(exe, reference), dict(SETTINGS, repeat=2),
                              {}, False, measure)
            self.assertTrue(result["valid"])
            self.assertEqual(len(result["rows"]), 16)
            self.assertEqual(result["status"], "complete")
            self.assertTrue(all(r["payload_equal"] for r in result["rows"]))
            self.assertEqual(result["rows"][8]["profile"], "candidate-resume")
            self.assertEqual(json.loads((root / "summary.json").read_text()), result)
            self.assertNotIn(str(files[0]), json.dumps(result))
            self.assertEqual(len(result["aggregates"]), 4)

    @patch("beta4_decoder_gate.tool_version", return_value="fixture")
    def test_failure_stops_and_does_not_publish_aggregates(self, _):
        for fault in ("payload", "evidence", "warm", "missing", "budget", "admission", "changed"):
            with self.subTest(fault=fault), tempfile.TemporaryDirectory() as work:
                root = Path(work)
                exe, _, files = self.fixture(root)
                def broken(*args):
                    row, report, payload = measure(*args)
                    name, phase = args[0], args[4]
                    if fault == "budget" and name == "candidate-budget":
                        report["decoder"]["decoder_threads"] = 8
                    elif fault == "admission" and name == "candidate-resume":
                        report["decoder"]["checkpoint_sequential"] = []
                    elif phase == "warm":
                        if fault == "payload":
                            payload[0] = "different"
                        elif fault == "evidence":
                            report["matches"][0]["offset_seconds"] = 1
                        elif fault == "warm":
                            report["metrics"]["decoder_processes"] = 1
                        elif fault == "missing":
                            report = None
                        elif fault == "changed":
                            files[0].write_bytes(b"modified")
                    return row, report, payload
                result = run_gate(root, files, plan(exe), SETTINGS, {}, False, broken)
                self.assertFalse(result["valid"])
                self.assertEqual(result["status"], "failed")
                self.assertNotIn("aggregates", result)


if __name__ == "__main__":
    unittest.main()
