//! Distinguish sampled timestamps from the enclosing estimated interval.
use serde_json::{Value, json};
use uncopy_core::{IntervalMatch, VisualInterval};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct SampleExtent {
    pub first: f64,
    pub last: f64,
    pub unsampled_leading: f64,
    pub unsampled_trailing: f64,
}

fn sample_extent(
    interval: VisualInterval,
    times: impl Iterator<Item = f64>,
) -> Option<SampleExtent> {
    let (mut first, mut last) = (f64::INFINITY, f64::NEG_INFINITY);
    for time in times {
        if !time.is_finite() {
            return None;
        }
        first = first.min(time);
        last = last.max(time);
    }
    if !first.is_finite()
        || !interval.start_seconds.is_finite()
        || !interval.end_seconds.is_finite()
        || interval.start_seconds > interval.end_seconds
        || first < interval.start_seconds - 1e-6
        || last > interval.end_seconds + 1e-6
    {
        return None;
    }
    Some(SampleExtent {
        first,
        last,
        unsampled_leading: (first - interval.start_seconds).max(0.0),
        unsampled_trailing: (interval.end_seconds - last).max(0.0),
    })
}

pub(super) fn extents(record: &IntervalMatch, swapped: bool) -> [Option<SampleExtent>; 2] {
    let left = sample_extent(
        record.left_interval,
        record.aligned_positions.iter().map(|&(left, _)| left),
    );
    let right = sample_extent(
        record.right_interval,
        record.aligned_positions.iter().map(|&(_, right)| right),
    );
    if swapped {
        [right, left]
    } else {
        [left, right]
    }
}

pub(super) fn extent_json(extent: Option<SampleExtent>) -> Value {
    match extent {
        None => json!({"status": "unavailable"}),
        Some(bounds) => json!({
            "status": "sample_timestamps_only",
            "first_seconds": bounds.first,
            "last_seconds": bounds.last,
            "unsampled_leading_seconds": bounds.unsampled_leading,
            "unsampled_trailing_seconds": bounds.unsampled_trailing,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn interval() -> VisualInterval {
        VisualInterval {
            start_seconds: 0.0,
            end_seconds: 7.025,
            coverage: 0.0,
        }
    }

    #[test]
    fn estimated_tail_is_not_a_sample() {
        let v = sample_extent(interval(), [0., 6.9].into_iter()).unwrap();
        assert_eq!(v.last, 6.9);
        assert!((v.unsampled_trailing - 0.125).abs() < 1e-12);
        assert_eq!(v.unsampled_leading, 0.);
    }

    #[test]
    fn reverse_timestamp_order_and_invalid_evidence() {
        let v = sample_extent(interval(), [6.9, 0.2, 4.0].into_iter()).unwrap();
        assert_eq!((v.first, v.last), (0.2, 6.9));
        assert!(sample_extent(interval(), std::iter::empty()).is_none());
        assert!(sample_extent(interval(), [0., f64::NAN].into_iter()).is_none());
        assert!(sample_extent(interval(), [0., 8.].into_iter()).is_none());
    }
}
