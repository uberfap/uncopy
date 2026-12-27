# Comparing what each file alone can account for

Generate a pair report with the checks you need, then read both keep-one
scenarios without reopening media:

```sh
uncopy analyze-pair a.mkv b.mkv --tracks --audio-tracks 8 --visual --audio --json-report pair.json
python tools/pair_retention.py pair.json
```

The consumer validates the original schema-1 report. Add `--json` for the
`uncopy.retention-review` view with snapshot identities and all uncovered
ranges on known timelines. It reports the original estimated visual and
acoustic coverage separately, not continuous or probe-capped coverage; a
gap on an unknown timeline has unknown duration. It does not check the
current files, read paths from the report, alter files or pick a keeper.

**Track slots and content differ.** If the left inventory lists two subtitle
streams and the right lists one, keeping the right cannot retain two *separate
reported subtitle slots*. This says nothing about whether the text is present
in that stream or burned into the video. Cover art is counted separately from
ordinary video. Unknown kinds and unavailable inventories never establish a
missing role. Metadata, chapters, visual quality and stream dispositions are
not compared by this consumer. An audio stream with a higher reported channel
count or sample rate than every audio stream in the retained file is flagged
as a format difference, not an audible-quality ranking. A missing value in
the retained inventory prevents a maximum-based claim for that property.

For decoded audio the consumer computes a maximum **one-to-one** pairing using
only direct reported sample matches. Two source tracks matching the same
destination do not count as two preserved tracks. The separate known-layout
count excludes matches with unreported channel layouts. With unfinished track
decodes, the maximum possible pairing is bounded by the smaller inventory and
by known disjoint pairs plus the number of untested endpoints. Each new pair
needs at least one such endpoint. This conservative bound distinguishes
“cannot pair every original track under this sample profile” from *content
loss*: re-encoded, shifted and partial audio can still be audibly the same.
No particular stream is designated redundant when multiple pairings are possible.
