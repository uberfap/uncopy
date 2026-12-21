"""Independent temporal truth for selected adversarial media controls.

Truth describes source-equivalent time on both sides, not matcher output.
This is diagnostic: unconfirmed, ambiguous and overextended evidence are
not proof that removal would preserve content.
"""

# (left start, right start, duration), in seconds; all selected edits run
# at source rate. Half-open intervals follow the frame/sample edit plan.
SEGMENTS = {
    "HL": ((0, 5, 3),),
    "AJ": ((0, 4, 4), (4, 12, 4), (8, 0, 4), (12, 8, 4)),
    "AN": ((0, 0, 7), (9, 9, 7)),
}
OFFSET_TOLERANCE_SECONDS = 0.125


def union_seconds(intervals):
    total = 0.0
    end = -float("inf")
    for start, stop in sorted(intervals):
        total += max(0.0, stop - max(start, end))
        end = max(end, stop)
    return total


def extents(record, modality, swapped):
    sides = ("right", "left") if swapped else ("left", "right")
    if modality == "visual":
        return tuple(
            (interval["start_seconds"], interval["end_seconds"])
            for side in sides
            for interval in (record[side + "_interval"],)
        )
    return tuple(
        (start, start + record["duration_seconds"])
        for side in sides
        for start in (record[side + "_start_seconds"],)
    )


def compare_segments(pair, modality, section):
    expected = SEGMENTS[pair]
    hits = [[] for _ in expected]
    outside = []
    for direct in section["direct_records"]:
        index = direct["index"]
        record = section["evidence"]["matches"][index]
        (left_a, left_b), (right_a, right_b) = extents(record, modality, direct["swapped"])
        supported = []
        matches_offset = False
        for j, (left, right, duration) in enumerate(expected):
            offset = right - left
            if abs((right_a - left_a) - offset) > OFFSET_TOLERANCE_SECONDS:
                continue
            matches_offset = True
            start = max(left, left_a, right_a - offset)
            stop = min(left + duration, left_b, right_b - offset)
            if start < stop:
                hits[j].append((start, stop))
                supported.append((start, stop))
        covered = union_seconds(supported)
        excess = max(left_b - left_a, right_b - right_a) - covered
        if not supported or excess > 1e-9:
            outside.append({
                "record_index": index,
                "kind": ("overextended" if supported else
                         "out_of_support" if matches_offset else "wrong_offset"),
                "seconds_outside_truth": max(0.0, excess),
            })
    return {
        "offset_tolerance_seconds": OFFSET_TOLERANCE_SECONDS,
        "expected": [
            {
                "left_start_seconds": left, "right_start_seconds": right,
                "duration_seconds": length,
                "overlap_seconds": union_seconds(hit),
            }
            for (left, right, length), hit in zip(expected, hits)
        ],
        "records_outside_truth": outside,
    }
