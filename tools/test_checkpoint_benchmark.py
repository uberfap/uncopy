"""Checkpoint measurement contract without running media subprocesses."""
import copy
from contextlib import redirect_stderr, redirect_stdout
from io import StringIO
import json
from types import SimpleNamespace
import tempfile
from pathlib import Path
import unittest
from unittest.mock import patch

import checkpoint_benchmark as benchmark
from test_evidence import candidate, report
from checkpoint_benchmark import (candidate_profiles, eligible_metadata, estimate_remaining, main,
                                  payloads, validate_checkpoint, validate_complete_payloads,
                                  compare_pass)


class CheckpointBenchmarkTests(unittest.TestCase):
    def test_exact_cfr_metadata_prefilter(self):
        fixture = {"streams": [{
            "codec_name": "h264", "r_frame_rate": "30000/1001",
            "avg_frame_rate": "30000/1001", "time_base": "1/30000",
            "start_time": "0.000000", "duration_ts": 3003000,
            "duration": "100.100000", "nb_frames": "3000"}],
            "format": {"format_name": "mov,mp4,m4a,3gp,3g2,mj2",
                       "start_time": "0.000000", "duration": "100.100000"}}
        self.assertTrue(eligible_metadata(fixture, 65, 180, 60))
        self.assertFalse(eligible_metadata(fixture, 65, 180, 120))
        for field, value in (("codec_name", "hevc"), ("avg_frame_rate", "30/1"),
                             ("time_base", "1/1000"), ("duration_ts", 3003001),
                             ("nb_frames", "2999"), ("start_time", "0.100"),
                             ("duration", "100.101"), ("side_data_list", [])):
            with self.subTest(field=field):
                bad = copy.deepcopy(fixture)
                bad["streams"][0][field] = value
                self.assertFalse(eligible_metadata(bad, 65, 180, 60))
        for field, value in (("duration", "100.103"), ("start_time", "0.001"),
                             ("format_name", "matroska,webm")):
            with self.subTest(field=field):
                bad = copy.deepcopy(fixture)
                bad["format"][field] = value
                self.assertFalse(eligible_metadata(bad, 65, 180, 60))
        bad = copy.deepcopy(fixture)
        bad["streams"].append(copy.deepcopy(bad["streams"][0]))
        self.assertFalse(eligible_metadata(bad, 65, 180, 60))

    def test_matrix_selection(self):
        self.assertEqual(candidate_profiles(), [(1, False), (4, False)])
        self.assertEqual(candidate_profiles(continuous=True),
                         [(1, False), (4, False), (1, True), (4, True)])
        self.assertEqual(candidate_profiles(preset="quick"), [(4, True)])
        self.assertEqual(candidate_profiles(preset="standard"), [(4, False), (4, True)])
        self.assertEqual(candidate_profiles(preset="exhaustive"),
                         candidate_profiles(continuous=True))
        self.assertEqual(candidate_profiles(profiles=["continuous:8", "segmented:2"]),
                         [(8, True), (2, False)])
        for kwargs in ({"batch": [4]}, {"batch": [1, 1]}, {"batch": [1, 9]},
                       {"profiles": ["ordinary"]}, {"profiles": ["continuous:0"]},
                       {"profiles": ["continuous:4", "continuous:4"]},
                       {"preset": "quick", "continuous": True},
                       {"preset": "quick", "batch": [1, 4]},
                       {"preset": "quick", "profiles": ["continuous:4"]}):
            with self.subTest(kwargs=kwargs), self.assertRaises(ValueError):
                candidate_profiles(**kwargs)

    def test_invalid_profiles_do_not_create_output(self):
        with tempfile.TemporaryDirectory() as work:
            output = Path(work) / "output"
            with self.assertRaises(SystemExit) as error:
                main(["--uncopy", str(Path(work) / "absent"), "--output-dir", str(output),
                      "--generated", "--profiles", "invalid"])
            self.assertEqual(error.exception.code, 2)
            self.assertFalse(output.exists())

    def test_invalid_thread_budget_does_not_create_output(self):
        with tempfile.TemporaryDirectory() as work:
            output = Path(work) / "output"
            for threads in ("0", "9"):
                with self.subTest(threads=threads), self.assertRaises(SystemExit) as error:
                    main(["--uncopy", str(Path(work) / "absent"),
                          "--output-dir", str(output), "--generated",
                          "--decoder-threads", threads])
                self.assertEqual(error.exception.code, 2)
                self.assertFalse(output.exists())

    def test_eta_separates_cold_and_warm_and_uses_profile_costs(self):
        candidates = [(4, True)]
        def row(batch, continuous, phase, seconds, problems=None):
            return dict(batch=batch, continuous=continuous, phase=phase,
                        pass_seconds=seconds, problems=problems or [])
        rows = [row(None, False, "cold", 100)]
        self.assertIsNone(estimate_remaining(rows, candidates, 2))
        rows.append(row(None, False, "warm", 2))
        self.assertEqual(estimate_remaining(rows, candidates, 2), 306)
        rows.extend([row(4, True, "cold", 150), row(4, True, "warm", 3)])
        self.assertEqual(estimate_remaining(rows, candidates, 2), 255)
        rows.extend([row(None, False, "cold", 100), row(None, False, "warm", 2)])
        self.assertEqual(estimate_remaining(rows, candidates, 2), 153)
        rows.extend([row(4, True, "cold", 900, ["failure"]), row(4, True, "warm", 3)])
        self.assertEqual(estimate_remaining(rows, candidates, 2), 0)

    def test_batch_and_storage_counters(self):
        row = dict(hits=0, decodes=8, writes=8, bytes_written=100, unpacked_bytes=200,
                   verification_batches=2, source_hashes=5, source_bytes_hashed=500)
        self.assertEqual(validate_checkpoint(row, 4, "cold"), [])
        self.assertEqual(validate_checkpoint({**row, "replay_bytes": 100}, 4, "cold"), [])
        for bad in [True, -1, 101, None]:
            self.assertTrue(validate_checkpoint({**row, "replay_bytes": bad}, 4, "cold"))
        self.assertTrue(validate_checkpoint(row, 1, "cold"))
        self.assertTrue(validate_checkpoint({**row, "verification_batches": 1}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "bytes_written": 201}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "writes": 7}, 4, "cold"))
        self.assertTrue(validate_checkpoint({**row, "hits": 1}, 4, "cold"))
        self.assertTrue(validate_checkpoint(row, 4, "warm"))
        warm = {k: 0 for k in row}
        self.assertEqual(validate_checkpoint(warm, 4, "warm"), [])
        self.assertTrue(validate_checkpoint({**warm, "decodes": True}, 4, "warm"))

    def test_complete_payload_multiset_and_actual_cold_decode_are_required(self):
        normal = dict(phase="cold", decoder_processes=2, decoded_samples=8,
                      fingerprint_payload_sha256=["a" * 64, "b" * 64], problems=[])
        validate_complete_payloads(normal, 2)
        self.assertEqual(normal["problems"], [])
        for patch in ({"fingerprint_payload_sha256": ["a" * 64]},
                      {"fingerprint_payload_sha256": ["a" * 64, "b" * 64, "c" * 64]},
                      {"fingerprint_payload_sha256": ["a" * 64, "bad"]},
                      {"decoder_processes": 0}, {"decoded_samples": 0},
                      {"decoder_processes": True}):
            row = {**normal, **patch, "problems": []}
            validate_complete_payloads(row, 2)
            self.assertTrue(row["problems"], patch)
        # Exact byte-identical copies use a single cache entry legitimately.
        row = dict(phase="warm", fingerprint_payload_sha256=["a" * 64], problems=[])
        validate_complete_payloads(row, 1)
        self.assertFalse(row["problems"])

    def test_compare_pass_requires_exact_invariant_counters(self):
        before = report([candidate()])
        after = copy.deepcopy(before)
        after["metrics"]["matching"][0]["rgb_comparisons"] += 1
        base = dict(problems=[], fingerprint_payload_sha256=["a" * 64])
        row = dict(base, problems=[])
        compare_pass(row, after, base, before)
        self.assertTrue(row["evidence_equal"])
        self.assertFalse(row["counters_equal"])
        self.assertTrue(row["problems"])

    def test_exact_payload_digest_ignores_only_key_and_checksum(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            path = root / "a.ucfp"
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"payload" + bytes(32))
            first = payloads(root)
            path.write_bytes(b"UNCPFP01" + b"x" * 32 + b"payload" + b"y" * 32)
            self.assertEqual(first, payloads(root))
            path.write_bytes(b"UNCPFP01" + bytes(32) + b"changed" + bytes(32))
            self.assertNotEqual(first, payloads(root))
            path.write_bytes(b"UNCPFP01")
            with self.assertRaises(ValueError):
                payloads(root)


class ResumeBenchmarkTests(unittest.TestCase):
    def setUp(self):
        work = tempfile.TemporaryDirectory()
        self.addCleanup(work.cleanup)
        self.root = Path(work.name)
        self.exe = self.root / "uncopy"
        self.exe.write_bytes(b"test executable")
        self.sources = [self.root / name for name in ("source.mp4", "clip.mp4")]
        for item in self.sources:
            item.write_bytes(item.name.encode())
        self.base = ["--uncopy", str(self.exe), "--output-dir", str(self.root),
                     "--preset", "quick", "--seconds", "5"]
        self.scans = []
        self.interrupt = None

    def fake_cli(self, command, **kwargs):
        def arg(option):
            return command[command.index(option) + 1]
        destination = Path(arg("--json-report"))
        cache = Path(arg("--cache-dir"))
        cache.mkdir(exist_ok=True)
        warm = destination.stem == "warm"
        checkpoint = "--checkpoint-seconds" in command
        self.scans.append((checkpoint, warm, destination))
        if self.interrupt == len(self.scans):
            destination.write_text("{", encoding="utf-8")
            raise KeyboardInterrupt
        data = report([candidate()])
        data["videos"] = [{"path": str(p)} for p in self.sources]
        data["decoder"] = {"hardware_requested": "software"}
        data["metrics"].update(discovered_files=len(self.sources), decoder_processes=0 if warm else 2,
                               decoded_samples=0 if warm else 80, grid_spool_bytes=0,
                               stages=[{"stage": "Load/decode fingerprints", "seconds": 1.0}])
        if checkpoint:
            data["decoder"].update(checkpoint_seconds=int(arg("--checkpoint-seconds")),
                                   checkpoint_batch_windows=int(arg("--checkpoint-batch-windows")),
                                   checkpoint_continuous=True)
            data["checkpoint"] = {"hits": 0, "decodes": 0 if warm else 4, "writes": 0 if warm else 4,
                                  "bytes_written": 0 if warm else 10, "unpacked_bytes": 0 if warm else 20,
                                  "verification_batches": 0 if warm else 1, "source_hashes": 2,
                                  "source_bytes_hashed": 10}
        if not warm:
            (cache / "scan.ucfp").write_bytes(b"UNCPFP01" + bytes(32) + b"payload" + bytes(32))
            (cache / "scan2.ucfp").write_bytes(b"UNCPFP01" + bytes(32) + b"second" + bytes(32))
        destination.write_text(json.dumps(data), encoding="utf-8")
        return SimpleNamespace(returncode=0)

    def invoke(self, before=None, *options):
        old = set(self.root.glob("checkpoint-*"))
        extra = ["--resume", str(before)] if before is not None else []
        with (redirect_stdout(StringIO()), redirect_stderr(StringIO()),
              patch.object(benchmark, "tool_version", return_value="fixed version"),
              patch.object(benchmark.platform, "platform", return_value="fixed platform"),
              patch.object(benchmark, "media_tool_hashes", return_value={"ffmpeg": "a" * 64, "ffprobe": "b" * 64}),
              patch.object(benchmark.subprocess, "run", self.fake_cli)):
            self.assertEqual(main([*self.base, *extra, *options, *map(str, self.sources)]), 0)
        return next(iter(set(self.root.glob("checkpoint-*")) - old))

    def test_interrupted_pair_is_rerun_in_a_fresh_cache_and_complete_pair_reused(self):
        self.interrupt = 4
        with self.assertRaises(KeyboardInterrupt):
            self.invoke()
        original, = self.root.glob("checkpoint-*")
        original_state = (original / "resume.json").read_bytes()
        self.scans.clear()
        self.interrupt = None
        resumed = self.invoke(original)
        self.assertEqual([(c, w) for c, w, _ in self.scans], [(True, False), (True, True)])
        self.assertTrue(all(path.is_relative_to(resumed) for _, _, path in self.scans))
        data = benchmark.read_json(resumed / "summary.json")
        self.assertEqual(data["resumed_passes"], 2)
        self.assertTrue(data["valid"])
        self.assertEqual(data["tool_sha256"], {"ffmpeg": "a" * 64, "ffprobe": "b" * 64})
        self.assertEqual(len(data["rows"]), 4)
        self.assertTrue(all(row["payload_equal"] and row["evidence_equal"] for row in data["rows"][1:]))
        self.assertEqual((original / "resume.json").read_bytes(), original_state)

        self.scans.clear()
        resumed_again = self.invoke(resumed)
        self.assertFalse(self.scans)
        data = benchmark.read_json(resumed_again / "summary.json")
        self.assertEqual(data["resumed_passes"], 4)
        self.assertEqual(len(data["aggregates"]), 2)

    def test_missing_tool_identity_is_rejected_before_output(self):
        for invalid in ({"ffmpeg": "a" * 64}, {"ffmpeg": None, "ffprobe": "b" * 64},
                        {"ffmpeg": "broken", "ffprobe": "b" * 64}):
            with self.subTest(invalid=invalid), redirect_stderr(StringIO()), \
                    patch.object(benchmark, "tool_version", return_value="fixed version"), \
                    patch.object(benchmark, "media_tool_hashes", return_value=invalid):
                with self.assertRaises(SystemExit) as error:
                    main([*self.base, *map(str, self.sources)])
                self.assertEqual(error.exception.code, 2)
                self.assertFalse(list(self.root.glob("checkpoint-*")))

    def test_binary_drift_during_first_pass_stops_before_warm_reuse(self):
        initial = {"ffmpeg": "a" * 64, "ffprobe": "b" * 64}
        changed = {**initial, "ffmpeg": "c" * 64}
        def identity():
            return changed if self.scans else initial
        with redirect_stdout(StringIO()), redirect_stderr(StringIO()), \
                patch.object(benchmark, "tool_version", return_value="fixed version"), \
                patch.object(benchmark.platform, "platform", return_value="fixed platform"), \
                patch.object(benchmark, "media_tool_hashes", side_effect=identity), \
                patch.object(benchmark.subprocess, "run", self.fake_cli):
            with self.assertRaisesRegex(ValueError, "changed during"):
                main([*self.base, *map(str, self.sources)])
        self.assertEqual(len(self.scans), 1)
        root, = self.root.glob("checkpoint-*")
        self.assertEqual(benchmark.read_json(root / "resume.json")["completed_profiles"], [])
        self.assertFalse(benchmark.read_json(root / "summary.json")["valid"])

    def test_global_reference_rejects_agreeing_second_trial_drift(self):
        def drift(command, **kwargs):
            result = self.fake_cli(command, **kwargs)
            destination = Path(command[command.index("--json-report") + 1])
            if "trial-2-" in destination.parent.name and destination.stem == "cold":
                cache = destination.parent / "cache" / "scan.ucfp"
                cache.write_bytes(b"UNCPFP01" + bytes(32) + b"drift" + bytes(32))
            return result
        with (redirect_stdout(StringIO()), redirect_stderr(StringIO()),
              patch.object(benchmark, "tool_version", return_value="fixed version"),
              patch.object(benchmark.platform, "platform", return_value="fixed platform"),
              patch.object(benchmark, "media_tool_hashes", return_value={"ffmpeg": "a" * 64, "ffprobe": "b" * 64}),
              patch.object(benchmark.subprocess, "run", drift)):
            code = main([*self.base, "--repeat", "2", *map(str, self.sources)])
        self.assertEqual(code, 1)
        root, = self.root.glob("checkpoint-*")
        data = benchmark.read_json(root / "summary.json")
        self.assertFalse(data["valid"])
        self.assertNotIn("aggregates", data)
        self.assertFalse(data["rows"][4]["global_payload_equal"])

    def test_resume_rejects_mutated_or_missing_reports_cache_and_changed_identity(self):
        original = self.invoke()
        profile = original / "trial-1-batch-None-continuous-0"
        for path in (profile / "cold.json", profile / "warm.json",
                     profile / "cache" / "scan.ucfp", self.exe, self.sources[0]):
            with self.subTest(path=path.name):
                saved = path.read_bytes()
                path.write_bytes(saved + b" ")
                self.scans.clear()
                with self.assertRaises(SystemExit) as error:
                    self.invoke(original)
                self.assertEqual(error.exception.code, 2)
                self.assertFalse(self.scans)
                path.write_bytes(saved)

        warm = profile / "warm.json"
        copied = self.root / "externally-saved-report"
        copied.write_bytes(warm.read_bytes())
        warm.unlink()
        with self.assertRaises(SystemExit):
            self.invoke(original)
        self.assertFalse(self.scans)
        try:
            warm.symlink_to(copied)
        except OSError:
            self.skipTest("cannot create symlinks on this host")
        with self.assertRaises(SystemExit):
            self.invoke(original)
        self.assertFalse(self.scans)

    def test_resume_rejects_changed_plan_and_saved_row_validation(self):
        original = self.invoke()
        self.scans.clear()
        with self.assertRaises(SystemExit) as error:
            self.invoke(original, "--jobs", "4")
        self.assertEqual(error.exception.code, 2)
        self.assertFalse(self.scans)

        manifest = original / "resume.json"
        entry = benchmark.read_json(manifest)
        entry["completed_profiles"][0]["rows"][1]["decoder_processes"] = 20
        manifest.write_text(json.dumps(entry), encoding="utf-8")
        with self.assertRaises(SystemExit) as error:
            self.invoke(original)
        self.assertEqual(error.exception.code, 2)
        self.assertFalse(self.scans)


    def test_resume_rejects_nonfinite_negative_or_implausible_times(self):
        original = self.invoke()
        self.scans.clear()
        manifest = original / "resume.json"
        saved = benchmark.read_json(manifest)
        for key, value in (("wall_seconds", True), ("wall_seconds", -1.0), ("wall_seconds", float("nan")),
                           ("pass_seconds", float("inf")), ("pass_seconds", 0.0)):
            with self.subTest(key=key, value=value):
                changed = copy.deepcopy(saved)
                row = changed["completed_profiles"][0]["rows"][0]
                row[key] = value
                manifest.write_text(json.dumps(changed), encoding="utf-8")
                with self.assertRaises(SystemExit) as error:
                    self.invoke(original)
                self.assertEqual(error.exception.code, 2)
                self.assertFalse(self.scans)

    def test_saved_generated_and_library_paths_cannot_escape_roots(self):
        origin = self.root / "checkpoint-original"
        generated = origin / "generated"
        generated.mkdir(parents=True)
        for name in ("source.mp4", "padded.mp4"):
            (generated / name).write_bytes(b"fixture")
        resumed = self.root / "checkpoint-resumed"
        resumed.mkdir()
        normal = [generated / name for name in ("source.mp4", "padded.mp4")]
        entry = {"files": list(map(str, normal)), "generated_from": origin.name}
        self.assertEqual(benchmark.resume_inputs(resumed, entry, ["generated"], self.root), normal)
        with self.assertRaises(ValueError):
            benchmark.resume_inputs(resumed, {**entry, "files": [str(self.sources[0]), str(normal[1])]},
                                    ["generated"], self.root)
        with self.assertRaises(ValueError):
            benchmark.resume_inputs(resumed, {**entry, "generated_from": "../" + origin.name},
                                    ["generated"], self.root)
        library = generated
        plan = ["library", str(library), 2, 20, 200]
        self.assertEqual(benchmark.resume_inputs(resumed, entry, plan, self.root), normal)
        with self.assertRaises(ValueError):
            benchmark.resume_inputs(resumed, {**entry, "files": list(map(str, self.sources))}, plan, self.root)

        normal[0].unlink()
        try:
            normal[0].symlink_to(self.sources[0])
        except OSError:
            self.skipTest("cannot create symlinks on this host")
        for selector in (["generated"], plan):
            with self.subTest(selector=selector), self.assertRaises(ValueError):
                benchmark.resume_inputs(resumed, entry, selector, self.root)
