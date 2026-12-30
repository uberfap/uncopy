"""Release smoke test for visual and PCM boundary probes on the planted A/N edit."""
import argparse
import json
from pathlib import Path
import subprocess
import tempfile
import wave

from validate_pair_report import validate
from adversarial_media import visual_motion_limits


def run(cli, *args):
    return subprocess.check_output([str(cli), *map(str, args)], timeout=120)


def visual(cli, left, right, path, probe=False):
    flags = ["--probe-visual-edges"] if probe else []
    result = subprocess.run(
        [str(cli), "analyze-pair", str(left), str(right), "--visual", *flags,
         "--json-report", str(path)], timeout=120, capture_output=True,
    )
    report = json.loads(path.read_bytes())
    validate(report)
    # A withheld ordinary motion candidate is not a decode failure; the
    # actual baseline and native edge/coverage checks below remain mandatory.
    assert result.returncode == 0 or (
        result.returncode == 1 and report["exact"]["status"] == "reported_profile"
        and visual_motion_limits(report, left, right)
    ), result.stderr
    return report


def acoustic(cli, left, right, path, probe=False):
    flags = ["--probe-audio-edges"] if probe else []
    result = subprocess.run(
        [str(cli), "analyze-pair", str(left), str(right), "--audio", *flags,
         "--json-report", str(path)], timeout=120, capture_output=True,
    )
    report = json.loads(path.read_bytes())
    validate(report)
    evidence = report["acoustic"]["evidence"]
    # Capped hypothesis searches are intentionally reported incomplete
    # (exit 1) even when both source decodes and the JSON export succeeded.
    assert result.returncode == 0 or (
        result.returncode == 1 and report["acoustic"]["status"] == "incomplete"
        and evidence["decoded_files"] == 2 and not evidence["issues"]
        and any(evidence[k] > 0 for k in ("suppressed_hypotheses", "suppressed_offsets", "suppressed_lookups"))
    ), result.stderr

    return report


def assert_unchanged(baseline, refined):
    assert baseline["coverage"] == refined["coverage"]
    assert baseline["acoustic"]["evidence"]["matches"] == refined["acoustic"]["evidence"]["matches"]
    assert "pcm_edge_probes" not in baseline["acoustic"]
    assert "probe_capped_coverage" not in baseline["acoustic"]


def exact_splice_cap(cli, left, right, directory, label, expected):
    baseline = acoustic(cli, left, right, directory / f"{label}-audio-baseline.json")
    refined = acoustic(cli, left, right, directory / f"{label}-audio-refined.json", probe=True)
    assert_unchanged(baseline, refined)
    edges = refined["acoustic"]["pcm_edge_probes"]
    assert edges["applied_end_caps"], edges
    assert any(
        p["evidence"].get("left_first_different_sample") == expected[0]
        and p["evidence"].get("right_first_different_sample") == expected[1]
        for p in edges["probes"]
    ), edges
    # The independent ground truth is one equal sample at the beginning
    # of the replacement, followed by the first unequal sample.
    cap = next(c for c in edges["applied_end_caps"]
               if c["left_end_seconds"] == expected[0] / 48000
               and c["right_end_seconds"] == expected[1] / 48000)
    for side, sample in zip(("left", "right"), expected):
        spans = refined["acoustic"]["probe_capped_coverage"][side]["spans"]
        assert max(s["end_seconds"] for s in spans
                   if cap["record_index"] in s["evidence_indices"]) == sample / 48000
    return baseline, refined


def ffmpeg(*args):
    return subprocess.check_output(
        ["ffmpeg", "-nostdin", "-v", "error", "-n", *map(str, args)], timeout=120
    )


def wav(path, samples):
    with wave.open(str(path), "wb") as out:
        out.setparams((1, 2, 48000, 0, "NONE", "not compressed"))
        out.writeframes(samples)


def acoustic_negatives(cli, a, n, directory):
    pcm_a, pcm_n = [ffmpeg("-i", src, "-map", "0:a:0", "-f", "s16le", "-") for src in (a, n)]
    assert len(pcm_a) == len(pcm_n) == 16 * 48000 * 2
    first = next(i for i in range(len(pcm_a)//2) if pcm_a[2*i:2*i+2] != pcm_n[2*i:2*i+2])
    assert first == 336001
    # One exact acoustic retrieval offset (16 hops) and a native-rate
    # uniform shift, established directly from the decoded bytes.
    shifted = directory / "shifted.wav"
    shift = 49152
    wav(shifted, bytes(shift * 2) + pcm_n)
    plain = directory / "plain.wav"
    wav(plain, pcm_a)
    for label, left, right, expected in (
        ("shifted", plain, shifted, (first, first + shift)),
        ("shifted-reverse", shifted, plain, (first + shift, first)),
    ):
        exact_splice_cap(cli, left, right, directory, label, expected)
    # Lossy streams may produce perceptual matches, but the probe must
    # not claim an exact native PCM boundary or cap those records.
    aac_a, aac_n = directory / "a.m4a", directory / "n.m4a"
    for src, dst in ((a, aac_a), (n, aac_n)):
        ffmpeg("-i", src, "-map", "0:a:0", "-c:a", "aac", dst)
    for label, left, right in (("lossy", aac_a, aac_n), ("lossy-reverse", aac_n, aac_a)):
        baseline = acoustic(cli, left, right, directory / f"{label}-baseline.json")
        refined = acoustic(cli, left, right, directory / f"{label}-refined.json", probe=True)
        assert_unchanged(baseline, refined)
        edges = refined["acoustic"]["pcm_edge_probes"]
        assert edges["probes"], edges
        assert all(p["evidence"]["status"] == "inconclusive" for p in edges["probes"]), edges
        assert not edges["applied_end_caps"]
        assert "probe_capped_coverage" not in refined["acoustic"]
    silence = directory / "silence.wav"
    wav(silence, bytes(len(pcm_a)))
    unrelated = directory / "unrelated.wav"
    ffmpeg("-f", "lavfi", "-i", "sine=f=110:r=48000:d=16", "-c:a", "pcm_s16le", unrelated)
    for left, right in ((silence, silence), (plain, unrelated), (unrelated, plain)):
        result = json.loads(run(cli, "probe-pcm-edge", left, right, "--at", "7.04"))
        assert result["result"]["status"] == "inconclusive", result


def observed_replacement(coverage):
    return sum(
        max(0.0, min(span["end_seconds"], 9) - max(span["start_seconds"], 7))
        for span in coverage["spans"]
        if span["status"] == "observed"
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy", type=Path, required=True)
    parser.add_argument("--media", type=Path, required=True)
    args = parser.parse_args()
    cli = args.uncopy.resolve(strict=True)
    a, n = (args.media / f"{stem}.mov" for stem in ("A", "N"))
    with tempfile.TemporaryDirectory() as temp:
        d = Path(temp)
        for label, left, right, replaced in [("an", a, n, "right"), ("na", n, a, "left")]:
            baseline = visual(cli, left, right, d / f"{label}-baseline.json")
            refined = visual(cli, left, right, d / f"{label}-refined.json", probe=True)
            assert baseline["coverage"] == refined["coverage"]
            assert baseline["visual"]["evidence"]["matches"] == refined["visual"]["evidence"]["matches"]
            edges = refined["visual"]["native_edge_probes"]
            assert edges["applied_end_caps"] and any(
                p["evidence"].get("first_different_seconds") == 7.0 for p in edges["probes"]
            )
            assert observed_replacement(refined["visual"]["probe_capped_coverage"][replaced]) == 0
            pcm = json.loads(run(cli, "probe-pcm-edge", left, right, "--at", "7.04"))
            assert pcm["sample_rate"] == 48000
            assert pcm["result"] == {
                "status": "sample_difference_observed", "first_different_sample": 336001,
            }
            baseline_audio, refined = exact_splice_cap(cli, left, right, d, label, (336001, 336001))
            # Other approximate alignments may still cover the replacement.
            # Only the probed direct record is shortened; the original
            # aggregate and every raw record remain intact.
            caps = refined["acoustic"]["pcm_edge_probes"]["applied_end_caps"]
            assert len(caps) == 1
            old = baseline_audio["acoustic"]["evidence"]["matches"][caps[0]["record_index"]]
            assert old["duration_seconds"] > caps[0]["left_end_seconds"]

        acoustic_negatives(cli, a, n, d)
    print("Both file orders passed visual and decoded PCM boundary checks, including shifted and negative controls")


if __name__ == "__main__":
    main()
