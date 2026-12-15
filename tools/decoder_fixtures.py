"""Small silent synthetic controls for decoder benchmarks. No library access."""
import subprocess


def encode(destination, *args):
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-n", "-filter_threads", "1",
                    *map(str, args), str(destination)], check=True, timeout=180)
    return destination


def generated_files(root, planar=False):
    root.mkdir()
    source = encode(root / "source.mp4", "-f", "lavfi", "-i", "testsrc2=s=1280x720:r=30:d=30",
                    "-c:v", "libx264", "-preset", "veryfast", "-threads", 3, "-g", 90,
                    "-sc_threshold", 0)
    turn = encode(root / "turn.mp4", "-ss", 11.375, "-i", source, "-t", 5.25,
                  "-vf", "transpose=clock,scale=360:640", "-c:v", "libx264",
                  "-threads", 2, "-preset", "fast")
    padded = encode(root / "padded.mkv", "-i", source, "-t", 9,
                    "-vf", r"scale=640:360,pad=640:480:0:60:black,select=not(eq(mod(n\,4)\,1))",
                    "-fps_mode", "vfr",
                    *(["-c:v", "libx264", "-pix_fmt", "yuv420p", "-threads", 2, "-preset", "fast"]
                      if planar else ["-c:v", "mpeg4", "-threads", 2, "-q:v", 3]))
    bars = encode(root / "bars.mp4", "-f", "lavfi", "-i", "smptebars=s=640x360:r=24:d=8",
                  "-c:v", "libx264", "-threads", 2)
    return [bars, padded, source, turn]


def localization(report):
    """Report planted mappings separately from equivalence to another executable."""
    from pathlib import Path
    from statistics import median

    expected = {"turn": 11.375, "padded": 0.0}
    located = set()
    off_target = 0
    unrelated = 0
    for match in report["matches"]:
        left, right = (Path(match[key]).stem for key in ("left", "right"))
        if "bars" in (left, right):
            unrelated += 1
            continue
        if "source" not in (left, right):
            # Two disjoint portions of the same repetitive pattern.
            off_target += 1
            continue
        query = right if left == "source" else left
        points = match["aligned_positions"]
        if not points:
            continue
        errors = [(a - b if left == "source" else b - a) - expected[query]
                  for a, b in points]
        if abs(median(errors)) > 0.25:
            off_target += 1
        elif points[-1][0] - points[0][0] >= 3:
            located.add(query)
    return dict(located=sorted(located), missed=sorted(expected.keys() - located),
                off_target_records=off_target, static_negative_records=unrelated)
