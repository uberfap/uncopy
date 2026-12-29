"""Bounded generated cross-modal audit. No private inputs, deletion decisions or network.

python tools/cross_modal_matrix.py --root NEW_DIR --baseline PATH --candidate PATH
Use --baseline alone initially, then --reuse --candidate PATH on the same fixtures.
Both executables are run on the identical verified bytes, in both report directions.
"""
import argparse
import array
import hashlib
import json
import math
from pathlib import Path
import random
import subprocess
import sys
import tempfile

from adversarial_segments import extents, union_seconds
from saturation_replay_controls import frames
from validate_pair_report import validate

FPS, RATE, SIZE = 32, 8000, 64
SHIFT = 4 + 1/FPS
FULL, CUT, PREFIX = [(0, 0, 12)], [(SHIFT, 0, 6)], [(0, 0, 6)]
# Coordinates are canonical left, right, duration; visual equivalence means
# shared footage, not uncropped pixel identity. Empty list = independent.
PLAN = {
    'AB': ('same A/V, different subtitle text', FULL, FULL, True),
    'AC': ('same video, independent audio', FULL, [], False),
    'AD': ('independent video, same audio', [], FULL, True),
    'AE': ('shifted and cropped excerpt, equalized excerpt audio', CUT, CUT, False),
    'AF': ('shifted excerpt, independent audio', CUT, [], False),
    'AG': ('common prefix, unrelated two-second picture and sound tail', PREFIX, PREFIX, False),
    'KH': ('same six-second picture and sound twice in a longer edit',
           [(0, 0, 6), (0, 8, 6)], [(0, 0, 6), (0, 8, 6)], False),
    'AQ': ('independent picture and sound', [], [], False),
}
MEDIA = 'ABCDEFGHKQ'


def save(path, data):
    path.write_text(json.dumps(data, indent=2, sort_keys=True) + '\n', encoding='utf-8')


def load(path):
    return json.loads(path.read_text(encoding='utf-8'))


def digest(path):
    with path.open('rb') as fp:
        return hashlib.file_digest(fp, 'sha256').hexdigest()


def run(cmd, timeout=90):
    return subprocess.run(list(map(str, cmd)), capture_output=True, timeout=timeout)


def ff(*args):
    r = run(['ffmpeg', '-nostdin', '-hide_banner', '-loglevel', 'error', '-n', *args]); r.check_returncode()
    return r.stdout


def signal(seed, eq=False):
    # Nonmusical independent random test oscillator bins; EQ changes gains only.
    rng = random.Random(seed)
    out = array.array('h'); p = q = 0.0
    for n in range(12*RATE):
        if n % 1664 == 0:
            lp, hp = (2*math.pi*x/1024 for x in (rng.randrange(24, 64), rng.randrange(242, 395)))
        p, q = (p+lp) % math.tau, (q+hp) % math.tau
        out.append(round((3600 if eq else 10000)*math.sin(p) + (10000 if eq else 4500)*math.sin(q)))
    if sys.byteorder != 'little': out.byteswap()
    return out.tobytes()


def generate(root):
    # Freeze the independent oracle before the first FFmpeg invocation.
    save(root/'truth.json', PLAN)
    v = [b''.join(f[::3] for f in frames(seed, 12*FPS)) for seed in (7103, 7611)]
    a = [signal(1703), signal(6109), signal(1703, eq=True)]
    maps = {}
    def clip(raw, start, span, step):
        return raw[round(start*step):round((start+span)*step)]
    for key in MEDIA:
        video = v[key in ('D','Q')]; audio = a[key in ('C','F','Q')]
        if key in 'EF':
            video = clip(video, SHIFT, 6, FPS*SIZE*SIZE)
            audio = clip(a[2] if key == 'E' else audio, SHIFT, 6, RATE*2)
        elif key in 'KQ': video, audio = video[:6*FPS*SIZE**2], audio[:6*RATE*2]
        elif key == 'G':
            video = v[0][:6*FPS*SIZE**2] + v[1][:2*FPS*SIZE**2]
            audio = a[0][:6*RATE*2] + a[1][:2*RATE*2]
        elif key == 'H':
            vs, au = v[0][:6*FPS*SIZE**2], a[0][:6*RATE*2]
            video, audio = vs + v[1][:2*FPS*SIZE**2] + vs, au + a[1][:2*RATE*2] + au
        width = 48 if key == 'E' else SIZE
        if width != SIZE:
            video = b''.join(video[i+8:i+8+width] for i in range(0,len(video),SIZE))
        raw, pcm, sub = root/'input.gray', root/'input.pcm', root/'input.srt'
        raw.write_bytes(video); pcm.write_bytes(audio)
        subtitle = 'Different test caption' if key == 'B' else 'Reference test caption'
        sub.write_text('1\n00:00:00,500 --> 00:00:01,500\n' + subtitle + '\n', encoding='utf-8')
        path = root/(key+'.mkv')
        ff('-f','rawvideo','-pix_fmt','gray','-s',f'{width}x{SIZE}','-r',FPS,'-i',raw,
           '-f','s16le','-ar',RATE,'-ac',1,'-i',pcm,'-i',sub,'-map','0:v:0','-map','1:a:0',
           '-map','2:s:0','-c:v','ffv1','-threads','1','-c:a','pcm_s16le','-c:s','srt',path)
        # Verify the generated media itself, independently of uncopy.
        if (ff('-i', path, '-map','0:v:0','-pix_fmt','gray','-threads','1','-f','rawvideo','-') != video
            or ff('-i', path, '-map','0:a:0','-f','s16le','-') != audio
            or subtitle.encode() not in ff('-i',path,'-map','0:s:0','-f','srt','-')):
            raise ValueError(f'{key}: decoded oracle disagrees with constructed media')
        maps[key] = digest(path)
        for p in raw, pcm, sub: p.unlink()
    save(root/'media-hashes.json', maps)


def score(spans, truth, incomplete):
    """Count aligned occurrences, not merely pairs with a reported record."""
    hits = [[] for _ in truth]; unsupported = 0; over = 0.0
    for (a,b),(c,d) in spans:
        valid = []
        for j,(x,y,t) in enumerate(truth):
            if abs((c-a)-(y-x)) > 0.125: continue
            lo,hi = max(x,a,c-y+x), min(x+t,b,d-y+x)
            if hi > lo: hits[j].append((lo,hi)); valid.append((lo,hi))
        if not valid: unsupported += 1
        else: over = max(over, max(b-a,d-c)-union_seconds(valid))
    # An occurrence is recovered only with at least half the planted span.
    cover = [round(union_seconds(h),4) for h in hits]
    result = ['TP' if length >= t/2 else ('unresolved' if incomplete else 'FN')
              for length,(_,_,t) in zip(cover,truth)]
    if not truth: result = ['FP' if spans else 'unresolved' if incomplete else 'TN']
    return dict(result=result, covered_seconds=cover, records=len(spans),
                unsupported_records=unsupported, max_record_overreach_seconds=round(max(over,0),4),
                incomplete=incomplete)


def endpoint_order(left, right, expected_left, expected_right):
    """Return whether the two reported inputs are reversed; reject other files.

    File identity is invariant under Windows 8.3 aliases and verbatim paths,
    unlike comparisons between textual paths (even after resolve()).
    """
    left, right = Path(left), Path(right)
    if left.samefile(expected_left) and right.samefile(expected_right):
        return False
    if left.samefile(expected_right) and right.samefile(expected_left):
        return True
    raise ValueError(f'unbound input in pair report: {left!s}, {right!s}')


def check_endpoint_identity():
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        a, b, wrong = (root / name for name in ('reference.mkv', 'excerpt.mkv', 'wrong.mkv'))
        for p in (a, b, wrong):
            p.touch()
        nested = root / 'nested'
        nested.mkdir()
        aliases = [nested / '..' / a.name]
        if sys.platform == 'win32':
            aliases.append(Path('\\\\?\\' + str(a.absolute())))
        for alias in aliases:
            assert endpoint_order(alias, b, a, b) is False
            assert endpoint_order(b, alias, a, b) is True
        for left, right in ((a, wrong), (a, a), (wrong, b)):
            try:
                endpoint_order(left, right, a, b)
            except ValueError:
                pass
            else:
                raise AssertionError('unbound or repeated endpoint accepted')


def ordinary(exe, root, pair, out):
    cmd = [exe,'analyze-pair',*(root/(k+'.mkv') for k in pair),'--visual','--audio',
           '--audio-tracks','2','--json-report',out]
    res = run(cmd); report = load(out); validate(report)
    incomplete = False
    rows, evidence = {}, {}
    canonical = pair if pair in PLAN else pair[::-1]
    swapped = pair != canonical
    if endpoint_order(report['left']['path'], report['right']['path'],
                      *(root/(key+'.mkv') for key in pair)):
        raise ValueError('reversed input in ordered pair report')
    for j,mode in enumerate(('visual','acoustic'),1):
        section = report[mode]; status = section['status']
        if status not in ('reported_profile','incomplete','scope_unknown') or section['evidence'].get('issues'):
            raise ValueError(f'{pair}/{mode}: unexpected stage state: {status}')
        incomplete |= status == 'incomplete'
        recs = [(section['evidence']['matches'][r['index']], r['swapped']) for r in section['direct_records']]
        spans = [extents(r,mode,rev != swapped) for r,rev in recs]
        rows[mode] = score(spans, PLAN[canonical][j],status=='incomplete')
        evidence[mode] = dict(status=status, direct=recs)
    if res.returncode and not (res.returncode==1 and incomplete): res.check_returncode()
    for field in ('exact','decoded_audio_tracks'):
        if report[field]['status'] != 'reported_profile': raise ValueError(f'{pair}: incomplete {field}')
    if report['exact']['groups']:
        raise ValueError(f'{pair}: distinct containers reported byte-identical')
    for side in ('left', 'right'):
        inventory = report['track_inventory'][side]
        if (inventory['status'] != 'reported_profile'
            or sorted(x['kind'] for x in inventory['streams']) != ['audio', 'subtitle', 'video']):
            raise ValueError(f'{pair}/{side}: missing or unexpected stream')
    evidence['exact'] = report['exact']
    rows['equal_decoded_audio'] = bool(report['decoded_audio_tracks']['matches'])
    rows['audio_track_truth_ok'] = rows['equal_decoded_audio'] == PLAN[canonical][3]
    for field in ('decoded_audio_tracks','track_inventory','coverage'):
        evidence[field] = report[field]
    evidence_text = json.dumps(evidence,sort_keys=True,separators=(',',':'))
    rows['evidence_sha256'] = hashlib.sha256(evidence_text.encode()).hexdigest()
    return rows


def optins(exe, root, out):
    # Orientation follows a probe's short-query contract, not ASR library ordering.
    rows = {}
    for query,target in [('F','A'),('E','A'),('G','A'),('K','H'),('Q','A')]:
        r = run([exe,'probe-phase',root/(query+'.mkv'),root/(target+'.mkv')]); r.check_returncode()
        p = json.loads(r.stdout); want = ([0.,8.] if target == 'H' else [SHIFT] if query in 'EF' else [0.] if query=='G' else [])
        offsets = [h['offset_seconds'] for h in p['sampled_hits']]
        rows['phase_'+query+target] = dict(status=p['status'], offsets=offsets, expected_offsets=want,
                recovered=sum(any(abs(t-x)<0.004 for x in offsets) for t in want),
                off_target=sum(not any(abs(x-t)<0.004 for t in want) for x in offsets),
                held_out_pairs=[h['held_out_pairs'] for h in p['sampled_hits']])
    for pair in ('AE','AF','AQ','EA','FA','QA'):
        path=out/('secondary-'+pair+'.json')
        r=run([exe,'find-audio','--secondary-anchors','--no-progress','--json-report',path,
               *(root/(k+'.mkv') for k in pair)])
        r.check_returncode(); p=load(path)
        if p['issues']: raise ValueError(p['issues'])
        canon=pair if pair[0]=='A' else pair[::-1]
        spans=[extents(m,'acoustic',endpoint_order(m['left'], m['right'],
                *(root/(key+'.mkv') for key in canon))) for m in p['matches']]
        rows['secondary_'+pair] = score(spans, PLAN[canon][2],any(p.get(k, 0) > 0 for k in ('suppressed_lookups','suppressed_offsets','suppressed_hypotheses')))
    return rows


def verify_optins(rows):
    # Check what this generated corpus can establish. A previously unsupported
    # positive may improve; do not make a documented recall gap mandatory.
    for name, row in rows.items():
        if name.startswith('phase_') and row['off_target']:
            raise ValueError(f'{name}: off-target phase witness')
    for key, count, status in [('FA', 1, 'supported_samples'), ('KH', 2, 'ambiguous'),
                               ('QA', 0, 'no_supported_samples')]:
        row = rows['phase_' + key]
        if (row['recovered'], row['status']) != (count, status):
            raise ValueError(f'{key}: expected {count} planted phase witnesses, status {status}')
    for key in ('AE', 'EA', 'AF', 'FA', 'AQ', 'QA'):
        row = rows['secondary_' + key]
        expected = ['TP'] if key in ('AE', 'EA') else ['TN']
        if row['result'] != expected or row['unsupported_records']:
            raise ValueError(f'{key}: secondary anchors disagree with audio oracle')


def main():
    ap=argparse.ArgumentParser(description=__doc__); ap.add_argument('--root',required=True,type=Path)
    ap.add_argument('--baseline',type=Path); ap.add_argument('--candidate',type=Path); ap.add_argument('--reuse',action='store_true')
    args=ap.parse_args(); root=args.root.resolve()
    check_endpoint_identity()
    if not (args.baseline or args.candidate): ap.error('specify at least one executable')
    if not args.reuse: root.mkdir(parents=True,exist_ok=False); generate(root)
    if load(root/'truth.json')!=json.loads(json.dumps(PLAN)): raise ValueError('ground truth changed')
    if load(root/'media-hashes.json')!={k:digest(root/(k+'.mkv')) for k in MEDIA}: raise ValueError('source hashes changed')
    for name,binary in [('baseline',args.baseline),('candidate',args.candidate)]:
        if not binary: continue
        exe=binary.resolve(strict=True); out=root/name; out.mkdir(exist_ok=False)
        report=dict(binary_sha256=digest(exe),binary_version=run([exe,'--version']).stdout.decode().strip(), pairs={})
        for pair in PLAN:
            for order in (pair,pair[::-1]):
                report['pairs'][order]=ordinary(exe,root,order,out/(order+'.json'))
                print(f"{name} {order}: " + ' '.join(f"{m}={report['pairs'][order][m]['result']}" for m in ('visual','acoustic')),flush=True)
        if name=='candidate': report['opt_in']=optins(exe,root,out)
        save(out/'summary.json',report)
        if name == 'candidate': verify_optins(report['opt_in'])
        for key, row in report['pairs'].items():
            if not row['audio_track_truth_ok']:
                raise SystemExit(f'{name}/{key}: whole-track equality mismatch')
            if any(row[mode]['unsupported_records'] for mode in ('visual', 'acoustic')):
                raise SystemExit(f'{name}/{key}: reported offset disagrees with oracle')
    if all((root/k/'summary.json').exists() for k in ('baseline','candidate')):
        b,c=[load(root/k/'summary.json') for k in ('baseline','candidate')]
        parity={k:x['evidence_sha256']==c['pairs'][k]['evidence_sha256'] for k,x in b['pairs'].items()}
        save(root/'default-parity.json',parity)
        if not all(parity.values()): raise SystemExit('Default evidence changed: inspect default-parity.json')


if __name__=='__main__': main()
