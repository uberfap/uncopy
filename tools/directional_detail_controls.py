"""Generate lossless controls for the optional quality-map command. No source media."""
import argparse
from collections import Counter
import json
import math
from pathlib import Path
import random
import subprocess
import tempfile


def ffmpeg(*args, data=None):
    subprocess.run(["ffmpeg", "-nostdin", "-v", "error", "-filter_threads", "1",
                    "-filter_complex_threads", "1", *map(str, args)], input=data, check=True)


def signal(seed):
    # Independent random low and high frequencies. Smooth details survive a mild blur;
    # added fine structure changes the local fine-to-broad gradient ratio.
    rng = random.Random(seed)
    waves = [(amp, freq * math.cos(angle), freq * math.sin(angle), rng.random()*6.28)
             for amp, freq in [(24,.10),(22,.15),(19,.22),(15,.31),(15,1.05),(14,1.36),(11,1.53)]
             for angle in [rng.uniform(0, 6.28)]]
    return bytes(max(0, min(255, round(128 + sum(a*math.sin(wx*x+wy*y+phase)
                 for a,wx,wy,phase in waves)))) for y in range(192) for x in range(320))


def run(exe, work):
    def path(name):
        return work / (name + ".mkv")

    def video(name, seed):
        # Four independently shifted patterns, one per second. Fixed dwell makes the
        # hand-set correspondence independent of frame-seek quantization.
        raster = signal(seed)
        frames = [raster[320*n:]+raster[:320*n] for n in (0,5,11,17)]
        ffmpeg("-f","rawvideo","-pix_fmt","gray","-s","320x192","-r","4","-i","pipe:0",
               "-an","-c:v","ffv1",path(name),data=b"".join(f*4 for f in frames))

    video("source", 7321)
    video("independent", 2027)

    for name, vf in [("blur","gblur=sigma=1.5"),("reduced","scale=160:96:flags=area"),
                     ("crop","crop=240:144:40:24"),("bars","pad=320:256:0:32")]:
        ffmpeg("-i",path("source"),"-vf",vf,"-an","-c:v","ffv1",path(name))

    for name, sign in [("leftdetail","lt"),("rightdetail","gte")]:
        ffmpeg("-i",path("source"),"-i",path("blur"),"-filter_complex",
               f"[0:v][1:v]blend=all_expr='if({sign}(X,W/2),A,B)'",
               "-an","-c:v","ffv1",path(name))

    def probe(a, b, *args):
        data = json.loads(subprocess.check_output([str(exe),"quality-map",str(path(a)),str(path(b)),
                              "--left-to","3","--right-to","3",*args]))
        assert data["format"] == "uncopy.sampled-detail-map"
        assert len(data["samples"]) == 3
        assert data["left"]["blake3"] and data["right"]["blake3"]
        for rows in [data["consensus_rows"]] + [s["rows"] for s in data["samples"]]:
            assert len(rows)==18 and all(len(row)==32 for row in rows)
        return data["consensus_rows"]

    seen = {}
    def tally(name,rows):
        seen[name]=dict(Counter("".join(rows)))
        return Counter("".join(rows))

    reference=tally("identity",probe("source","source"))
    assert reference["="] >= 100 and not (reference["L"]+reference["R"])
    for name in ("blur","reduced"):
        forward=probe("source",name)
        backward=probe(name,"source")
        assert [row.translate(str.maketrans("LR","RL")) for row in forward]==backward
        counts=tally(name,forward)
        assert counts["L"]>=60 and counts["L"]>=4*counts["R"], counts
    for name, option in [("crop",("--left-region","8,8,48,48")),
                         ("bars",("--right-region","0,8,64,48"))]:
        counts=tally(name,probe("source",name,*option))
        assert counts["="]>=100 and not (counts["L"]+counts["R"]), counts
    mixed=probe("leftdetail","rightdetail")
    tally("opposing-halves",mixed)
    for symbol,start,end in (("L",0,15),("R",17,32)):
        counts=Counter("".join(row[start:end] for row in mixed))
        assert counts[symbol]>=40 and not counts["R" if symbol=="L" else "L"], counts
    counts=tally("unrelated",probe("source","independent"))
    assert not (counts["L"]+counts["R"]+counts["="]),counts
    print(json.dumps(seen,sort_keys=True))


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--uncopy",type=Path,required=True)
    args=parser.parse_args()
    with tempfile.TemporaryDirectory() as tmp:
        run(args.uncopy.resolve(),Path(tmp))
