# Cross-modal audit: fixed sample, known source timelines

The same picture doesn't imply the same sound, and matching picture and sound don't establish subtitle equality. This local CLI check keeps those questions separate. It tests eight selected relationships, **not all 45 possible pairs**, in a ten-container library. No real media, deletion operation or library-wide recall estimate is involved.

## Reproduce

From the repository root with Python 3.11+ and FFmpeg on PATH, point the harness at two previously built CLI executables:

```sh
python tools/cross_modal_matrix.py --root /tmp/new-cross-modal-run --baseline /path/to/0.6.5/uncopy --candidate /path/to/candidate/uncopy
python -m unittest discover -s tools -p 'test_cross_modal_matrix.py'
```

The root must be a **new directory**. To split work, run with just `--baseline`, then use `--reuse --candidate …` on that same root. Existing per-build results are never overwritten. The directory preserves ground truth, generated media and hashes, 32 directional pair reports, optional acoustic reports, measurements and parity checks. Output from the visual phase probe is summarized with every reported offset and held-out count. No external Python dependencies.

Before encoding, the harness writes the intended source intervals and stream relationships to `truth.json`. It generates seeded 64×64, 32 fps grayscale frames, two independent nonmusical 8 kHz oscillator signals, and one timed text cue. Every decoded frame, PCM sample and subtitle message is checked against its constructed source before uncopy sees a file. Different captions use identical timing. One copy changes the gain balance of two frequency bands without changing their frequency sequences. Tests use FFV1, PCM and SubRip in Matroska: useful for ground truth, **not** a codec/compression benchmark.

## Ordinary pair evidence

Locally tested with Linux FFmpeg 7.1.6 and Python 3.12.16; both CLIs identify as 0.6.5.

- Baseline Rust sources match the [0.6.5 release](https://github.com/uberfap/uncopy/commit/a791a7a6551ab93ecd1f3dcc13d42acf74c5a277); executable SHA-256 `ed152da30c91e528da151230bf34f3111ea672d437df973a4382bff207b8321b`.
- [Combined candidate](https://github.com/uberfap/uncopy/commit/1810f280baa523144e174e00b06d9bf11e068895), tree `19b990bb265a57b740c8a0819fca85d9db4fe11c`; executable SHA-256 `c3e1efd98420596ca769787cd31fb4dbd0fd0fcdd57a814b2770429fd1146008`.

Both argument orders gave the results below. Numbers are **union seconds within the known common span**, not estimated runtime or a guarantee of matching unexamined content. “No hit” is correct only when the independent oracle says the sources are unrelated. A positive occurrence must have at least half the planted span and a start-offset error no greater than 125 ms; unmatched reports and interval overreach are also counted.

| Pair and ground truth | Visual | Acoustic |
|---|---|---|
| AB, same 12 s picture/sound, **different captions** | 12.000 | 11.968* |
| AC, same picture, independent sound | 12.000 | No hit |
| AD, independent picture, same sound | No hit | 11.968* |
| AE, 6 s excerpt at 4.03125 s, horizontal center crop to width 48, altered frequency balance | **Miss** | **Miss** |
| AF, same off-grid 6 s excerpt without crop, independent sound | **Miss** | No hit |
| AG, common first 6 s with unrelated 2 s replacement ending | 6.000 | 6.000*, plus 0.016 beyond the common boundary |
| KH, same 6 s segment repeated at 0 and 8 s, with an unrelated gap | 6.000 twice | 5.952 twice* |
| AQ, independent picture and sound | No hit | No hit |

\* The ordinary acoustic stage reports incomplete search for these positives; supported intervals are still present. No reported alignment lacked a planted offset. The whole decoded audio track matched only for AB and AD, in both directions. No pair had whole-file byte equality. Subtitle enumeration in AB establishes **presence**, not content equality; both versions of the caption are real and different. Repetition in H is not a second distinct source.

Across all 16 directional reports, the baseline and candidate had identical normalized default evidence (exact-file groups, modality status and direct records, coverage, stream inventories and decoded audio track evidence). This compares evidence for the same input paths, not entire JSON serialization or all possible inputs.

## Explicit opt-ins

| Candidate-only test | What happened |
|---|---|
| `probe-phase F A` | Recovered 4.031 s versus 4.03125 s planted; 22 held-out pairs. The ordinary visual run missed it. |
| `probe-phase E A` | Outside profile: the crop **plus** timing shift remains a visual miss. |
| `probe-phase G A` | Outside profile, not a substitute for the ordinary partial-prefix result. |
| `probe-phase K H` | Offsets 0 and 8 s, 22 held-out pairs each; correctly returned **ambiguous**, not an arbitrary winner. |
| `probe-phase Q A` | No supported samples. |
| `find-audio --secondary-anchors`, AE and EA | Recovered 5.952/6 s in both orders; two supported reports per order, maximum reported overreach 0.0633 s. |
| Secondary anchors, AF/FA and AQ/QA | No acoustic reports for either independent-sound control in either direction. |

Phase is directional: the shorter query goes first. These opt-ins produce experimental evidence, not changes to defaults. None demonstrates that an entire file, caption, stream or unique ending can be dropped.
