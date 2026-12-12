//! Conservative review hints, not match probabilities or rejection rules.
use super::{DetailEvidence, LocalMotionEvidence};

const STATIC_THRESHOLD: f64 = 0.6;
const MOTION_THRESHOLD: f64 = 0.5;
const MIN_MOTION_SUPPORT: usize = 2;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Corroboration {
    Corroborated,
    Conflicting,
    Weak,
    Insufficient,
}

impl Corroboration {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Corroborated => "corroborated",
            Self::Conflicting => "conflicting",
            Self::Weak => "weak",
            Self::Insufficient => "insufficient",
        }
    }
}

#[derive(Debug)]
pub struct ReviewHint {
    pub category: Corroboration,
    pub static_cosine: Option<f64>,
    pub static_source: Option<&'static str>,
    pub motion_cosine: Option<f64>,
    pub motion_support: usize,
    pub static_agrees: Option<bool>,
    pub motion_agrees: Option<bool>,
}

fn classify(static_agrees: Option<bool>, motion_agrees: Option<bool>) -> Corroboration {
    match (static_agrees, motion_agrees) {
        (Some(true), Some(true)) => Corroboration::Corroborated,
        (Some(false), Some(false)) => Corroboration::Weak,
        (Some(_), Some(_)) => Corroboration::Conflicting,
        _ => Corroboration::Insufficient,
    }
}

/// A descriptive triage hint. The existing matcher rank is deliberately
/// independent of this hint. The thresholds are experimental, not calibrated.
pub fn review_hint(detail: &DetailEvidence, motion: &LocalMotionEvidence) -> ReviewHint {
    let mut candidates = Vec::new();
    if detail.baseline.len() >= 3
        && let Some(v) = detail.baseline_cosine
        && v.is_finite()
    {
        candidates.push((v, "baseline"));
    }
    if let Some(t) = detail.chosen_trial.and_then(|i| detail.trials.get(i))
        && t.samples.len() / 2 >= 2
        && let Some(v) = t.validation_cosine
        && v.is_finite()
    {
        candidates.push((v, "timing_validation"));
    }
    if let Some(s) = &detail.spatial
        && s.validation_samples.len() >= 2
        && s.validation_cosine.is_finite()
    {
        candidates.push((s.validation_cosine, "spatial_validation"));
    }
    // A best observed static signal, not a held-out estimate of the
    // maximum's generalization. Each candidate retains its source.
    let best = candidates
        .into_iter()
        .reduce(|a, b| if b.0 > a.0 { b } else { a });
    let static_agrees = best.map(|(v, _)| v >= STATIC_THRESHOLD);
    let motion_cosine = motion.corrected_median_cosine.filter(|v| v.is_finite());
    let motion_agrees = if motion.corrected_informative >= MIN_MOTION_SUPPORT
        && motion.issue.is_none()
        && motion.transitions.iter().all(|t| t.issue.is_none())
    {
        motion_cosine.map(|v| v >= MOTION_THRESHOLD)
    } else {
        None
    };
    let category = classify(static_agrees, motion_agrees);
    ReviewHint {
        category,
        static_cosine: best.map(|(v, _)| v),
        static_source: best.map(|(_, source)| source),
        motion_cosine,
        motion_support: motion.corrected_informative,
        static_agrees,
        motion_agrees,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn disagreement_and_missing_support_are_not_rejections() {
        use Corroboration::*;
        assert_eq!(classify(Some(true), Some(true)), Corroborated);
        assert_eq!(classify(Some(false), Some(false)), Weak);
        assert_eq!(classify(Some(true), Some(false)), Conflicting);
        assert_eq!(classify(Some(false), Some(true)), Conflicting);
        assert_eq!(classify(Some(true), None), Insufficient);
        assert_eq!(classify(None, Some(false)), Insufficient);
        assert_eq!(classify(None, None), Insufficient);
    }
}
