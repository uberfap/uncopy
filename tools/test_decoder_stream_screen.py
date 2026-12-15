"""Exercise bounded packet hashing, strict rejection and privacy of summary data."""
import copy
import hashlib
from pathlib import Path
import subprocess
import sys
import tempfile
import unittest
from unittest.mock import patch

from decoder_stream_screen import PacketDigest, bounded_probe, library_files, screen

HEADER = ("a" * 64, 0, 2, 1.0)


def packet(pts=0, dts=-1, duration=1, flags="K__", digest="b", extra=""):
    return (f"packet|codec_type=video|stream_index=0|pts={pts}|dts={dts}|"
            f"duration={duration}|size=99|flags={flags}|data_hash=SHA256:{digest * 64}"
            f"{extra}\n").encode()


def signature(second=None):
    value = PacketDigest(HEADER)
    value.add(packet())
    value.add(packet(pts=1, dts=0, flags="___") if second is None else second)
    return value.finish()


class StreamScreenTests(unittest.TestCase):
    def test_digest_binds_order_timing_flags_and_payload(self):
        expected = signature()
        self.assertEqual(len(expected), 64)
        self.assertEqual(expected, signature())
        for second in (packet(pts=2, dts=0, flags="___"),
                       packet(pts=1, dts=0, duration=2, flags="___"),
                       packet(pts=1, dts=0, flags="K__"),
                       packet(pts=1, dts=0, flags="___", digest="c")):
            self.assertNotEqual(expected, signature(second))
        other = PacketDigest(("c" * 64, 0, 2, 1.0))
        other.add(packet())
        other.add(packet(pts=1, dts=0, flags="___"))
        self.assertNotEqual(expected, other.finish())

    def test_malformed_incomplete_or_extra_packets_are_refused(self):
        for row in (packet(flags="___"), packet(duration=0), packet(dts=2**63),
                    packet(extra="|side_data_type=New Extradata"),
                    packet(extra="|pts=3"), packet(digest="x"),
                    packet().replace(b"stream_index=0", b"stream_index=1"),
                    packet().replace(b"|size=99", b"")):
            with self.subTest(row=row), self.assertRaises(ValueError):
                PacketDigest(HEADER).add(row)
        value = PacketDigest(HEADER)
        value.add(packet())
        with self.assertRaises(ValueError):
            value.finish()
        with self.assertRaises(ValueError):
            value.add(packet(pts=1, dts=-1, flags="___"))
        value.add(packet(pts=1, dts=0, flags="___"))
        with self.assertRaises(ValueError):
            value.add(packet(pts=2, dts=1, flags="___"))

    def test_probe_timeout_stderr_and_bounds(self):
        real_popen = subprocess.Popen
        def execute(code, maximum=128, total=256, timeout=2):
            def launch(_args, **kwargs):
                return real_popen([sys.executable, "-c", code], **kwargs)
            lines = []
            with patch("decoder_stream_screen.subprocess.Popen", side_effect=launch):
                bounded_probe([], lines.append, maximum, total, timeout)
            return lines
        self.assertEqual(execute("print('ok')"), [b"ok\n"])
        for code, maximum, total, timeout in (
            ("print('x'*200)", 128, 256, 2),
            ("print('x'*80); print('x'*80)", 128, 128, 2),
            ("import sys; sys.stdout.write('truncated')", 128, 256, 2),
            ("import sys; print('error', file=sys.stderr)", 128, 256, 2),
            ("import time; time.sleep(10)", 128, 256, 0.1),
            ("raise SystemExit(1)", 128, 256, 2)):
            with self.subTest(code=code), self.assertRaises(ValueError):
                execute(code, maximum, total, timeout)

    def test_only_header_collisions_require_packet_enumeration(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            files = [root / name for name in ("a.mp4", "b.mp4", "unique.mp4", "unsupported.mp4")]
            for path in files:
                path.write_bytes(b"fixture")
            def probe(path, timeout):
                if path == files[3]:
                    return None
                return ("a" * 64 if path != files[2] else "c" * 64, 0, 2, 1.0)
            with patch("decoder_stream_screen.header", side_effect=probe), patch(
                    "decoder_stream_screen.packet_signature", return_value="b" * 64) as packets:
                result, groups = screen(files)
            self.assertEqual(packets.call_count, 2)
            self.assertEqual(result["header_admitted"], 3)
            self.assertEqual(result["shortlisted_files"], 2)
            self.assertEqual(result["proposed_duplicate_files"], 1)
            self.assertEqual(result["group_sizes"], [2])
            self.assertEqual(result["proposed_duplicate_duration_seconds"], 1.0)
            self.assertNotIn(str(root), str(result))
            self.assertNotIn("b" * 64, str(result))
            self.assertEqual(len(groups), 1)
            with patch("decoder_stream_screen.header", side_effect=probe), patch(
                    "decoder_stream_screen.packet_signature", side_effect=ValueError("private path")):
                failed, groups = screen(files)
            self.assertEqual(failed["rejected"]["packet_failed"], 2)
            self.assertEqual(groups, [])
            self.assertNotIn("private path", str(failed))

    def test_mutation_after_probe_is_not_proposed(self):
        with tempfile.TemporaryDirectory() as work:
            paths = [Path(work) / name for name in ("a.mp4", "b.mp4")]
            for path in paths:
                path.write_bytes(b"fixture")
            def packet_probe(path, info, timeout):
                if path == paths[1]:
                    paths[0].write_bytes(b"modified source")
                return "b" * 64
            with patch("decoder_stream_screen.header", return_value=HEADER), patch(
                    "decoder_stream_screen.packet_signature", side_effect=packet_probe):
                result, groups = screen(paths)
            self.assertEqual(result["rejected"]["changed"], 1)
            self.assertEqual(groups, [])

    def test_library_selection_is_bounded_and_deterministic(self):
        with tempfile.TemporaryDirectory() as work:
            root = Path(work)
            for name in ("z.mp4", "a.MOV", "b.m4v", "ignore.txt"):
                (root / name).write_bytes(b"x")
            paths, truncated = library_files(root, 2)
            self.assertEqual([p.name for p in paths], ["a.MOV", "b.m4v"])
            self.assertTrue(truncated)
            paths, truncated = library_files(root, 3)
            self.assertEqual(len(paths), 3)
            self.assertFalse(truncated)


if __name__ == "__main__":
    unittest.main()
