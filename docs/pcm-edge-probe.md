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
