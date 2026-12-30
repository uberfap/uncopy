#!/usr/bin/env python3
"""Independent exact and codec replay-cap controls; no real user media."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from evidence import require
from saturation_replay_controls import frames
from saturation_motion_sensitivity import stream_encode, true_cut
from saturation_exact_anchor_controls import reencode


def scan(exe, root, label, files, jobs=1):
    out=root/(label+".json")
    subprocess.run([exe,"find-excerpts","--sampling","dense","--saturation-replay","--jobs",str(jobs),"--no-progress","--json-report",out,*files],timeout=180,check=True,stdout=subprocess.DEVNULL)
    r=json.loads(out.read_bytes());s=r["saturation_replay"]
    require(not r["issues"] and not r["partial_videos"] and r["suppressed_lookups"]>0 and s["unresolved"]
            and s["attempted_pairs"]==1 and s["truncated_pairs"]==1 and s["skipped_budget_pairs"]==0,
            "fixture must enter previously admitted truncated coarse replay")
    require(s["charged_posting_visits"]<=12_000_000 and s["verification_work"]<=750_000,
            "residual recovery exceeded original scan budget")
    return r


def check(r, expected, lossy=False):
    s=r["saturation_replay"]
    require(s["attempted_truncated_exact_anchor_pairs"]==s["attempted_truncated_texture_anchor_pairs"]==1
            and s["reused_anchor_hypotheses"]>=128,
            "new residual retry path did not reuse fully tested coarse hypotheses")
    require(len(r["matches"])==len(expected), "missing or unrelated replay interval")
    for offset in expected:
        m=next((m for m in r["matches"] if m["offset_seconds"]==offset),None)
        require(m is not None and m["sampling_hz"]==8 and m["left_interval"]["coverage"]==1
                and m["right_interval"]["start_seconds"]==offset and m["right_interval"]["end_seconds"]==offset+8
                and m["spatial_match"]=="FullFrame" and m["transform"]=="Identity"
                and (m["mean_rgb_error"]<=2 if lossy else m["mean_rgb_error"]==0)
                and m["ambiguous"]==(len(expected)>1), "recovered interval not at exact independently planted position")
    print(expected,"lossy" if lossy else "exact",s["charged_posting_visits"],s["verification_work"],s["reused_anchor_hypotheses"],flush=True)


def run(exe,reference,root):
    for amp in (12,13,14):
        target=root/f"a-target-{amp}.mkv";q=root/f"z-query-{amp}.mkv"
        stream_encode(target,frames(277,2800,amplitude=amp));true_cut(target,q,2200,64)
        new=scan(exe,root,f"positive-{amp}",[target,q]);check(new,[275])
        if reference:
            old=scan(reference,root,f"positive-{amp}-prior",[target,q]);require(not old["matches"],"prior missed-plant counterexample no longer reproduced")
        if amp==14:
            parallel=scan(exe,root,"positive-14-j2",[target,q],jobs=2);check(parallel,[275]);require(parallel["matches"]==new["matches"],"worker-count evidence mismatch")
    target=root/"a-target-14.mkv";negative=root/"z-independent.mkv";stream_encode(negative,frames(185,64,amplitude=14))
    new=scan(exe,root,"negative",[target,negative]);check(new,[])
    repeated=root/"a-repeat.mkv";q=root/"z-repeat.mkv";source=list(frames(277,2800,amplitude=14));source[40:104]=source[2200:2264]
    stream_encode(repeated,source);true_cut(repeated,q,2200,64)
    new=scan(exe,root,"repeat",[repeated,q]);check(new,[5,275])
    if reference:
        old=scan(reference,root,"repeat-prior",[repeated,q]);require(len(old["matches"])==1 and old["matches"][0]["offset_seconds"]==5,"prior early occurrence not reproduced")
        same=next(m.copy() for m in new["matches"] if m["offset_seconds"]==5);same["ambiguous"]=old["matches"][0]["ambiguous"]
        require(same==old["matches"][0],"residual pass changed existing measured early evidence")
    lossy=root/"z-query-lossy.mp4";reencode(root/"z-query-14.mkv",lossy)
    new=scan(exe,root,"lossy",[target,lossy]);check(new,[275],lossy=True)
    if reference:
        old=scan(reference,root,"lossy-prior",[target,lossy]);require(not old["matches"],"prior codec miss not reproduced")


def main():
    p=argparse.ArgumentParser(description=__doc__);p.add_argument("--uncopy",type=Path,required=True);p.add_argument("--reference",type=Path);args=p.parse_args()
    with TemporaryDirectory(prefix="uncopy-truncated-replay-") as d: run(args.uncopy.resolve(),args.reference.resolve() if args.reference else None,Path(d))

if __name__=="__main__": main()
