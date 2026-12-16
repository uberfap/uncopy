"""Reproduce the absolute-vs-relative sampling phase difference in FFmpeg.

This is a mechanism control, not a proof of real-file hardware parity.
No private media or GPU required. The fixed-origin filter is experimental;
actual graph restarts and origin acquisition need independent validation.
"""
import re
import shutil
import subprocess
import unittest


@unittest.skipUnless(shutil.which("ffmpeg"), "FFmpeg required")
class TimelineOrigin(unittest.TestCase):
    def frames(self, time_base, origin, expression):
        prefix = f"settb=1/{time_base},setpts=PTS+{origin},"
        result = subprocess.run(
            ["ffmpeg", "-hide_banner", "-nostats", "-v", "info",
             "-filter_threads", "1", "-f", "lavfi", "-i",
             "testsrc2=size=64x64:rate=30:duration=2",
             "-vf", prefix + expression + ",showinfo=checksum=1",
             "-fps_mode", "passthrough", "-f", "null", "-"],
            capture_output=True, text=True, check=True, timeout=30,
        )
        rows = re.findall(r"n:\s*\d+\s+pts:\s*(-?\d+)\s+pts_time:\s*\S+.*?checksum:([0-9A-Fa-f]+)",
                          result.stderr)
        return [(int(pts), checksum) for pts, checksum in rows]

    def test_nonzero_origin_changes_absolute_bucket_selection(self):
        normal = r"select=isnan(prev_selected_t)+gt(floor(t*8)\,floor(prev_selected_t*8))"
        recovery = r"select=isnan(prev_selected_t)+not(eq(floor(t*8)\,floor(prev_selected_t*8)))"

        reference = self.frames(30000, 600, "setpts=PTS-STARTPTS," + normal)
        absolute = self.frames(30000, 600, recovery)
        fixed = self.frames(30000, 600, "setpts=PTS-600," + recovery)
        self.assertEqual(len(reference), 16)
        self.assertEqual(reference, fixed)
        # Relative timestamps from the absolute selector reproduce the
        # observed 30 fps / 8 Hz phase pattern without private media.
        self.assertEqual([pts for pts, _ in reference[:12]],
                         [0, 4000, 8000, 12000, 15000, 19000,
                          23000, 27000, 30000, 34000, 38000, 42000])
        self.assertEqual([pts - 600 for pts, _ in absolute[:12]],
                         [0, 4000, 7000, 11000, 15000, 19000,
                          22000, 26000, 30000, 34000, 37000, 41000])
        self.assertNotEqual([checksum for _, checksum in reference],
                            [checksum for _, checksum in absolute])


    def test_observed_stream_timebase_and_start_tick(self):
        normal = r"select=isnan(prev_selected_t)+gt(floor(t*8)\,floor(prev_selected_t*8))"
        recovery = r"select=isnan(prev_selected_t)+not(eq(floor(t*8)\,floor(prev_selected_t*8)))"
        reference = self.frames(15360, 353, "setpts=PTS-STARTPTS," + normal)
        absolute = self.frames(15360, 353, recovery)
        fixed = self.frames(15360, 353, "setpts=PTS-353," + recovery)
        self.assertEqual(len(reference), 16)
        self.assertEqual(reference, fixed)
        self.assertEqual([pts for pts, _ in reference[:12]],
                         [0, 2048, 4096, 6144, 7680, 9728,
                          11776, 13824, 15360, 17408, 19456, 21504])
        self.assertEqual([pts - 353 for pts, _ in absolute[:12]],
                         [0, 2048, 3584, 5632, 7680, 9728,
                          11264, 13312, 15360, 17408, 18944, 20992])
        self.assertNotEqual(reference, absolute)


if __name__ == "__main__":
    unittest.main()
