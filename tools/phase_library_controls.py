#!/usr/bin/env python3
"""Exercise the actual opt-in library scanner on planted clips, no private media."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
from tempfile import TemporaryDirectory

from sampling_phase_controls import FPS, FRAME_BYTES, encode, frames, probe


def scan(exe, paths, budget, env=None, ok=True):
    proc = subprocess.run([exe, "find-phase-excerpts", "--max-pairs", str(budget), *paths],
                          capture_output=True, text=True, timeout=180, env=env)
    if ok:
        assert proc.returncode == 0, proc.stderr
    else:
        assert proc.returncode != 0, proc.stdout
    report = json.loads(proc.stdout)
    assert report["format"] == "uncopy.phase-library" and report["schema_version"] == 1
    return report


def cases(exe, root):
    rgb = b"".join(frames(73, 16*FPS))
    q1 = rgb[161*FRAME_BYTES:(161+6*FPS)*FRAME_BYTES]
    noise = b"".join(frames(91, 6*FPS))
    source = root/"long-a.mkv"
    twice = root/"long-b.mkv"
    a, b, c = [root/f"short-{x}.mkv" for x in "abc"]
    encode(source, rgb, "ffv1")
    encode(twice, q1+noise+q1, "ffv1")
    encode(a, q1, "libx264")
    encode(b, b"".join(frames(123, 6*FPS)), "ffv1")
    encode(c, q1[:FPS*FRAME_BYTES]+b"".join(frames(991, 5*FPS)), "ffv1")
    files = [source, a, b, twice, c]
    plan = scan(exe, files, 0)
    assert plan["eligible_pairs"] == plan["budget_skipped_pairs"] == 6
    assert {row["status"] for row in plan["pairs"]} == {"pair_budget_skipped"}
    assert all(v == 0 for k,v in plan["work"].items() if k != "metadata_probes")
    assert scan(exe, files[::-1], 0) == plan
    # Count actual decoder invocations independently on POSIX. Windows still
    # checks the exact same row, hash and returned counter assertions below.
    env = os.environ.copy()
    if os.name == "posix":
        import shlex
        ffmpeg = shutil.which("ffmpeg")
        assert ffmpeg
        bindir = root/"bin"
        bindir.mkdir()
        shim = bindir/"ffmpeg"
        logfile = root/"decodes.log"
        shim.write_text("#!/bin/sh\necho decode >> "+shlex.quote(str(logfile))+
                        "\nexec "+shlex.quote(ffmpeg)+' "$@"\n', encoding="utf-8")
        shim.chmod(0o755)
        env["PATH"] = str(bindir)+os.pathsep+env["PATH"]
    full = scan(exe, files[::-1], 6, env=env)
    assert full["budget_skipped_pairs"] == 0
    assert all(s["issue"] is None and len(s["revalidated_blake3"]) == 64 for s in full["sources"])
    w = full["work"]
    assert w["query_decode_attempts"] == 3 and w["target_decode_attempts"] == 2
    assert w["checked_pairs"] == 6 and w["hash_attempts"] == 10
    assert w["completed_full_hash_bytes"] == 2*sum(p.stat().st_size for p in files)
    if os.name == "posix":
        assert logfile.read_text().splitlines() == ["decode"]*5
    names = [Path(s["path"]).name for s in full["sources"]]
    for row in full["pairs"]:
        q,t = names[row["query_index"]], names[row["target_index"]]
        oracle = probe(exe, root/q, root/t)
        assert row["status"] == oracle["status"]
        assert row["sampled_hits"] == oracle["sampled_hits"]
        if q == a.name:
            offsets = [hit["offset_seconds"] for hit in row["sampled_hits"]]
            if t == source.name:
                assert row["status"] == "supported_samples" and abs(offsets[0]-161/FPS) <= .0021
            else:
                assert row["status"] == "ambiguous" and len(offsets) == 2
                assert all(abs(x-y) <= .0021 for x,y in zip(sorted(offsets), [0,12]))
        else:
            assert row["status"] == "no_supported_samples" and not row["sampled_hits"]
    limited = scan(exe, files, 2)
    assert limited == scan(exe, files[::-1], 2)
    assert limited["budget_skipped_pairs"] == 4 and limited["work"]["checked_pairs"] == 2
    assert all(row["sampled_hits"] is None for row in limited["pairs"][2:])
    # Failed metadata doesn't silently turn into a negative or suppress other results.
    bad = root/"invalid.mkv"
    bad.write_bytes(b"not media")
    partial = scan(exe, [a,source,bad], 1, ok=False)
    assert partial["pairs"][0]["status"] == "supported_samples"
    assert sum(s["role"] == "unknown_duration" for s in partial["sources"]) == 1
    # Container tail and argument caps are visible before touching frame data.
    longtail = root/"long-tail.mkv"
    encode(longtail, rgb[:130*FRAME_BYTES], "ffv1", 2)
    tail = scan(exe, [a,longtail], 0)
    assert sum(s["target_tail_outside_window"] for s in tail["sources"]) == 1
    for extra in [("--max-pairs","65",a,source), (a,a)]:
        proc = subprocess.run([exe, "find-phase-excerpts", *extra], capture_output=True, timeout=30)
        assert proc.returncode != 0 and not proc.stdout
    # Mutate only a disposable generated input *after* FFmpeg decoded it.
    # Its evidence must disappear without discarding the other valid pair.
    if os.name == "posix":
        changing = root/"changing.mkv"
        shutil.copyfile(source, changing)
        shim.write_text("#!/bin/sh\n"+shlex.quote(ffmpeg)+' "$@" || exit $?\n'
                        'for word in "$@"; do if [ "$word" = '+shlex.quote(str(changing))+
                        ' ]; then printf x >> '+shlex.quote(str(changing))+'; fi; done\n', encoding="utf-8")
        invalidated = scan(exe, [a,changing,twice], 2, env=env, ok=False)
        rows = {Path(invalidated["sources"][r["target_index"]]["path"]).name: r
                for r in invalidated["pairs"]}
        assert rows[changing.name]["status"] == "source_revalidation_failed"
        assert rows[changing.name]["sampled_hits"] is None
        assert rows[twice.name]["status"] == "ambiguous"
    print(f"6 selected pairs, {w['query_decode_attempts']} query + {w['target_decode_attempts']} target decodes "
          f"(pairwise: 12), {w['checked_hypotheses']} verified hypotheses, "
          f"{w['completed_full_hash_bytes']} full hash bytes. All evidence equals pair oracle; "
          "single planted hit, double occurrence ambiguous, 4 negative pairs. "
          "Reordering, plan-only, budget, 64s horizon, bad metadata and source revalidation controls passed.")

if __name__ == "__main__":
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("uncopy", type=Path)
    args = ap.parse_args()
    with TemporaryDirectory() as d:
        cases(str(args.uncopy.resolve()), Path(d))
