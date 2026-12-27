# Experimental decoded PCM edge probe

`uncopy probe-pcm-edge LEFT RIGHT --at 7.04` compares a half-second
window centered on an estimated boundary. It compares exact, signed
16-bit samples by decoded ordinal. Both files need exactly one mono
`pcm_s16le` stream with the same sample rate. There is no alignment
search, resampling, mixing or channel selection.

The probe requires an equal, informative anchor in the first ~31 ms of
the window and reports the first unequal sample, a fully checked window
with no difference, or an explicit inconclusive result. It checks
source identities after decoding. Decoding starts at the beginning
without seeking; the window must fit in the first 30 seconds.

The output does not certify container timing, presentation equivalence,
other tracks, or safe removal. It does not modify acoustic matches.

## Optional acoustic report boundary review

`uncopy analyze-pair LEFT RIGHT --audio --probe-audio-edges --json-report pair.json`
adds diagnostics to the unified pair report. It considers at most 16 direct
acoustic records in their original order and probes at most two trailing
edges (half-second native PCM windows, each within the first 30 seconds).
Both streams must meet the same single-channel, native same-rate signed
16-bit PCM requirements as the standalone probe. The corresponding
decoded-ordinal offset must be an integer number of native samples;
fractional offsets are inconclusive. The probe does not align by container
PTS, search for a different offset or resample the audio.

If the equal informative anchor is followed by a first unequal sample
strictly inside both estimated record extents, the report adds a separate
`acoustic.probe_capped_coverage` view. The respective first differing
sample ordinals divided by the native sample rate cap only that record
on both sides. A difference at the endpoint, no observed difference,
unsupported stream, missed anchor, incomplete decode or unprobed record
does not alter coverage. Other alignments can still cover the same region.
Original acoustic records and original coverage remain untouched.

`acoustic.pcm_edge_probes` records native stream indices, rate, window
starts, paired observed ordinals, budget and applied caps. This is a
decoded-ordinal estimate review, not sample-equality verification across
the whole interval, container timing, confirmation of resampling
equivalence, or permission to delete media. No coverage fraction is
inferred for an unknown total extent.
