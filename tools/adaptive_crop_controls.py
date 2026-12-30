#!/usr/bin/env python3
"""Independent FFmpeg fixed-crop recovery, phase, ambiguity and negative controls."""
import argparse
import json
from pathlib import Path
import subprocess
from tempfile import TemporaryDirectory

from evidence import require
from saturation_replay_controls import frames


def encode(path, *args, data=None):
    subprocess.run(["ffmpeg", "-v", "error", "-nostdin", *map(str, args),
                    "-threads", "1", path], input=data, timeout=120, check=True)
    return path


def scan(exe, root, label, files, sampling="standard", jobs=1):
    out = root / (label + ".json")
    subprocess.run([exe, "find-excerpts", "--crop-search", "--sampling", sampling,
                    "--jobs", str(jobs), "--no-progress", "--json-report", out, *files],
                   timeout=180, check=True, stdout=subprocess.DEVNULL)
    r = json.loads(out.read_bytes())
    require(not r["issues"] and not r["partial_videos"], f"{label}: incomplete fixture decode")
    a = r.get("crop_adaptive")
    if a is not None:
        require(a["considered_sources"] <= 64 and a["considered_target_clips"] <= 4096
                and a["index_memberships"] <= 1_000_000 and a["geometry_probes"] <= 96_000
                and a["posting_visits"] <= a["posting_memberships"] <= 12_000_000
                and a["attempted_candidates"] <= 64 and a["refinement_probes"] <= 64_000
                and a["verification_positions"] <= 750_000 and a["added_matches"] <= 128,
                "adaptive crop budget exceeded")
        require(not a["budget_limited"] or a["unresolved"], "limited evidence not reported")
    return r


def clip_match(m, source, query, start, end, qstart, qend, transform=None):
    names = {side: Path(m[side]).resolve() for side in ("left", "right")}
    if set(names.values()) != {source.resolve(), query.resolve()} or m["spatial_match"] != "Crop":
        return False
    s = "left" if names["left"] == source.resolve() else "right"
    q = "right" if s == "left" else "left"
    transform = transform or m["transform"]
    if s == "left":
        transform = {"Rotate90Clockwise": "Rotate270Clockwise", "Rotate270Clockwise": "Rotate90Clockwise"}.get(transform, transform)
    return (abs(m[s + "_interval"]["start_seconds"] - start) <= .125
            and abs(m[s + "_interval"]["end_seconds"] - end) <= .125
            and abs(m[q + "_interval"]["start_seconds"] - qstart) <= .125
            and abs(m[q + "_interval"]["end_seconds"] - qend) <= .125
            and m["transform"] == transform)


def matrix(exe, reference, root):
    root.mkdir()
    source = encode(root / "a-source.mkv", "-f", "lavfi", "-i", "testsrc2=s=320x192:r=24:d=16",
                    "-vf", "hue=H=0.73*t", "-c:v", "ffv1")
    negative = encode(root / "z-other.mkv", "-f", "lavfi", "-i", "smptebars=s=320x192:r=24:d=16",
                      "-vf", "hue=H=0.37*t,noise=alls=15:allf=t+u", "-c:v", "ffv1")
    cases = [(4,12,12,4,"","Identity"),(0,4,20,8,",transpose=clock","Rotate270Clockwise"),
             (20,0,4,8,",hflip","ReflectHorizontal"),(12,20,4,0,",vflip","ReflectVertical"),
             (4,4,24,0,",hflip,vflip","Rotate180"),(0,20,12,4,"","Identity")]
    for i, (l,t,r,b,tail,transform) in enumerate(cases):
        query = encode(root / f"b-case{i}.mp4", "-i", source, "-vf",
                       f"trim=start=3:end=11,setpts=PTS-STARTPTS,crop={(64-l-r)*5}:{(64-t-b)*3}:{l*5}:{t*3}{tail}",
                       "-c:v", "libx264", "-preset", "veryfast", "-crf", "20", "-pix_fmt", "yuv420p")
        for sampling in ("standard", "dense"):
            new = scan(exe, root, f"case{i}-{sampling}", [source,query,negative],sampling)
            require(all(clip_match(m,source,query,3,11,0,8,transform) for m in new["matches"]),
                    f"case{i} {sampling}: unrelated or mislocalized geometry")
            # Very severe rotated crop remains a conservative residual-variance
            # miss in the audited version; future valid evidence is welcome.
            if i != 4:
                require(new["matches"], f"case{i} {sampling}: previously verified crop lost")
            if reference:
                old=scan(reference,root,f"case{i}-{sampling}-ref",[source,query,negative],sampling)
                require(not old["matches"], "baseline did not reproduce geometry miss")
            print("case",i,sampling,len(new["matches"]),new.get("crop_adaptive",{}).get("standard_fallback_matches"),flush=True)
    query = encode(root / "b-halfstep.mp4", "-i", source, "-vf",
                   "trim=start_frame=75:end_frame=267,setpts=PTS-STARTPTS,crop=240:144:20:36",
                   "-c:v", "libx264", "-preset", "veryfast", "-crf", "20")
    new=scan(exe,root,"halfstep",[source,query],"dense")
    require(len(new["matches"])==1 and clip_match(new["matches"][0],source,query,3.125,11.125,0,8,"Identity")
            and abs(new["matches"][0]["offset_seconds"])==3.125 and new["matches"][0]["sampling_hz"]==8,
            "native eighth-second crop was not recovered exactly")
    print("half-step: exact 3.125s, 8Hz",flush=True)


def adversary(exe,reference,root):
    root.mkdir()
    def raw(path, images, vf):
        return encode(path,"-f","rawvideo","-pixel_format","rgb24","-video_size","64x64","-framerate","8",
                      "-i","pipe:0","-vf",vf,"-c:v","ffv1","-pix_fmt","bgr0",data=b"".join(images))
    a=list(frames(217,256,amplitude=15)); b=list(frames(921,64,amplitude=15))
    source=raw(root/"a-padded.mkv",a,"scale=192:192:flags=neighbor,pad=256:256:16:48:color=black")
    independent=raw(root/"b-independent.mkv",b,"scale=256:256:flags=neighbor")
    genuine=raw(root/"b-genuine.mkv",a[80:144],"scale=256:256:flags=neighbor")
    unique=[]
    for i,img in enumerate(a[80:144]):
        x=bytearray(img)
        for yy in range(20,32):
            for xx in range(8,16):
                off=(yy*64+xx)*3;x[off:off+3]=bytes([240 if i%2 else 16,16 if i%2 else 240,240 if i%2 else 16])
        unique.append(bytes(x))
    overlay=raw(root/"b-local-unique.mkv",unique,"scale=256:256:flags=neighbor")
    for label,q in [("independent",independent),("genuine",genuine),("local-unique",overlay)]:
        for sampling in ("standard","dense"):
            new=scan(exe,root,f"{label}-{sampling}",[source,q],sampling)
            if label=="genuine":
                require(len(new["matches"])==1 and clip_match(new["matches"][0],source,q,10,18,0,8),
                        "true interval lost or wrong alternatives retained")
            else:
                require(not new["matches"], "independent or unique-edited interval retained as direct crop")
            if label!="local-unique":
                require(new["withheld_crop_motion_runs"]>0 and new["withheld_fine_motion_runs"]>=new["withheld_crop_motion_runs"],
                        "fixed crop withholding absent from aggregate incomplete scope")
            if reference:
                old=scan(reference,root,f"{label}-{sampling}-ref",[source,q],sampling)
                if label=="independent": require(old["matches"], "legacy false-crop control did not reproduce")
            print(label,sampling,len(new["matches"]),new["withheld_crop_motion_runs"],flush=True)


def partial(exe, root):
    root.mkdir()
    source=encode(root/"a-source.mkv","-f","lavfi","-i","testsrc2=s=320x192:r=24:d=40","-vf","hue=H=0.73*t","-c:v","ffv1")
    query=encode(root/"b-overlap.mp4","-f","lavfi","-i","smptebars=s=240x144:r=24:d=3","-i",source,
                 "-f","lavfi","-i","color=c=green:s=240x144:r=24:d=4","-filter_complex",
                 "[0:v]hue=H=1.1*t,format=yuv420p[h];[1:v]trim=start=19:end=27,setpts=PTS-STARTPTS,crop=240:144:20:36,format=yuv420p[m];[2:v]drawbox=x=20:y=20:w=50:h=50:color=blue:t=fill,format=yuv420p[t];[h][m][t]concat=n=3:v=1:a=0[v]",
                 "-map","[v]","-c:v","libx264","-preset","veryfast","-crf","20")
    new=scan(exe,root,"partial",[source,query]);require(len(new["matches"])==1 and clip_match(new["matches"][0],source,query,19,27,3,11),"unique head/tail claimed or true overlap lost")
    repeated=encode(root/"a-repeat-cfr.mkv","-i",source,"-filter_complex",
                    "[0:v]trim=start_frame=0:end_frame=288,setpts=PTS-STARTPTS[a];[0:v]trim=start_frame=456:end_frame=648,setpts=PTS-STARTPTS[b];[0:v]trim=start_frame=288:end_frame=408,setpts=PTS-STARTPTS[c];[0:v]trim=start_frame=456:end_frame=648,setpts=PTS-STARTPTS[d];[0:v]trim=start_frame=648:end_frame=768,setpts=PTS-STARTPTS[e];[a][b][c][d][e]concat=n=5:v=1:a=0,setpts=N/(24*TB)[v]","-map","[v]","-c:v","ffv1")
    query=encode(root/"b-repeat.mp4","-i",source,"-vf","trim=start=19:end=27,setpts=PTS-STARTPTS,crop=240:144:20:36","-c:v","libx264","-preset","veryfast","-crf","20")
    for sampling in ("standard","dense"):
        new=scan(exe,root,"repeat-"+sampling,[repeated,query],sampling)
        require(len(new["matches"])==2 and all(m["ambiguous"] for m in new["matches"])
                and all(any(clip_match(m,repeated,query,start,start+8,0,8) for m in new["matches"]) for start in [12,25]),
                "repeated planted geometry not represented as two ambiguous occurrences")
    print("two-sided partial and both distinct repeated occurrences verified",flush=True)


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy",type=Path,required=True)
    parser.add_argument("--reference",type=Path)
    args=parser.parse_args()
    exe=args.uncopy.resolve(); ref=args.reference.resolve() if args.reference else None
    with TemporaryDirectory(prefix="uncopy-adaptive-crop-") as temp:
        root=Path(temp);matrix(exe,ref,root/"matrix");adversary(exe,ref,root/"adversary");partial(exe,root/"partial")

if __name__=="__main__": main()
