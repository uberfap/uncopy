"""Resource monitoring controls, independent of GPU or psutil availability."""
import subprocess
import sys
import tempfile
import threading
import unittest
from unittest.mock import patch

import decoder_telemetry as telemetry


class ResourceTests(unittest.TestCase):
    def test_missing_and_partial_counters_are_not_zero(self):
        host = telemetry.HostSamples()
        host.add([((1, 0), 1024, {"cpu_seconds": 0.5}),
                  ((2, 0), None, {"cpu_seconds": 1.0})])
        host.add([((1, 0), 2048, {"cpu_seconds": 1.5, "read_bytes": 4})])
        result = host.summary()
        self.assertEqual(result["incomplete_polls"], 1)
        self.assertEqual(result["summed_rss_bytes"]["max"], 2048)
        self.assertEqual(result["cpu_seconds"]["observed_total"], 2.5)
        self.assertEqual(result["read_bytes"]["observed_total"], 4)
        self.assertIsNone(result["write_bytes"]["observed_total"])
        self.assertEqual(result["cpu_seconds"]["processes_observed"], 2)
        self.assertNotIn("pid", str(result))

    def test_process_identity_and_tracking_budget(self):
        host = telemetry.HostSamples()
        with patch.object(telemetry, "MAX_PROCESSES", 2):
            host.add([((1, 0), 2, {"cpu_seconds": 2})])
            host.add([((1, 1), 3, {"cpu_seconds": 1})])
            host.add([((2, 0), 5, {"cpu_seconds": 1})])
        result = host.summary()
        self.assertTrue(result["limit_reached"])
        self.assertEqual(result["cpu_seconds"]["observed_total"], 3)
        self.assertEqual(result["summed_rss_bytes"]["max"], 3)

    def test_gpu_columns_and_missing_decoder_metric(self):
        gpu = telemetry.GpuSamples()
        gpu.add("0, 555.12, 5, 80, 1000, 8000, 51\n1, 555.12, 20, N/A, 2, 4000, 45")
        gpu.add("0, 555.12, 15, 60, 1200, 8000, 52\n1, 555.12, 30, [Not Supported], 4, 4000, 46")
        gpu.add("invalid output")
        result = gpu.summary()
        self.assertEqual(result["failed_polls"], 1)
        first, second = result["devices"]
        self.assertEqual(first["compute_percent"]["mean"], 10)
        self.assertEqual(first["decode_percent"]["mean"], 70)
        self.assertEqual(first["vram_used_mib"]["max"], 1200)
        self.assertIsNone(second["decode_percent"]["max"])
        self.assertEqual(second["decode_percent"]["samples"], 0)
        self.assertNotIn("index", str(result))

    def test_missing_nvidia_tool_is_explicit(self):
        with patch.object(telemetry.subprocess, "run", side_effect=FileNotFoundError):
            result = telemetry.collect_gpu(threading.Event(), 0)
        self.assertEqual(result["status"], "nvidia_smi_unavailable")

    def test_gpu_failed_command_is_not_zero_utilization(self):
        run = subprocess.CompletedProcess([], 1, "", "no devices")
        with patch.object(telemetry.subprocess, "run", return_value=run):
            result = telemetry.collect_gpu(threading.Event(), 0)
        self.assertEqual(result["status"], "no_observations")
        self.assertEqual(result["failed_polls"], 1)
        self.assertEqual(result["devices"], [])

    def test_monitored_process_preserves_exit_status_and_errors_are_optional(self):
        with tempfile.TemporaryFile() as output:
            with patch.object(telemetry, "collect_host", side_effect=RuntimeError("private path")), \
                    patch.object(telemetry, "collect_gpu", return_value={"status": "absent"}):
                code, elapsed, result = telemetry.monitored_run(
                    [sys.executable, "-c", "import sys; sys.exit(7)"], output)
        self.assertEqual(code, 7)
        self.assertGreater(elapsed, 0)
        self.assertEqual(result["host"]["status"], "collector_error")
        self.assertNotIn("private path", str(result))
        self.assertEqual(result["nvidia"]["status"], "absent")

    def test_missing_psutil_is_explicit(self):
        with patch.dict(sys.modules, {"psutil": None}):
            result = telemetry.collect_host(123, threading.Event(), 0.1)
        self.assertEqual(result["status"], "psutil_unavailable")
