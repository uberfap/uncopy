# Directional detail map (opt-in)

`uncopy quality-map left.mkv right.mkv --left-to 12 --right-to 12` prints a JSON
diagnostic for **already aligned** time ranges. Use `--left-from` and
`--right-from` for nonzero starts. A descending range samples in reverse.
For known crops or padding, specify `--left-region x,y,width,height` and/or
`--right-region x,y,width,height` in the displayed frame's normalized 64×64
grid. For example, `--right-region 0,8,64,48` excludes one eighth of the
right frame at the top and bottom. Region selection measures only the selected
part: it cannot establish that the excluded part is empty or dispensable.

Each 32×18 map describes a centered, aspect-preserving 1920×1080 display plane.
Rows run top to bottom. Coordinates refer to the displayed, selected regions,
not original pixels. Three pairs of first-stream 8-bit luma frames are sought
at the midpoints of the three thirds. The times are *requested positions*,
not certified PTS. Sources are fully hashed before and after the six decodes.
Each decode uses the existing quality probe's 12 s and 4096×2160-pixel bounds.
Hashing cost grows with file size. Rotation beyond decoder autorotation,
translation, perspective, moving regions, non-square-pixel compensation and
automatic registration are **not** performed by this command.

The map uses the same locally correlated fine/broad gradients as the existing
viewer detail measurement. A frame needs at least 24 comparable tiles and
at least twice as many comparable tiles as explicitly rejected ones before it
can report spatial votes. Pixels outside shared bounds and weak/uncorrelated
patches do not pick a side. Two left/right votes on a tile can corroborate
each other only if the third vote agrees or is comparable. Similar edges are
reported in the consensus only if all three agree. Repeated static frames are
not independent evidence. Samples may also come from the wrong time, camera
angle, or track if the supplied alignment is wrong.

The legend and both source BLAKE3 hashes are in the output. L/R means stronger
sampled *correlated grayscale edge definition* at this spot, not more unique
footage, a better original, or a recommendation about which file to keep.
Sharpening or compression artifacts can affect these scores. Color, sound,
subtitles, between-sample coverage and full-resolution equivalence are not
tested. A disagreement or an unknown tile is not proof of missing content.

Generated Linux/Windows-compatible control command:
`python tools/directional_detail_controls.py --uncopy target/release/uncopy`
(use `uncopy.exe` on Windows). Requires FFmpeg on PATH.
