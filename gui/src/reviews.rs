//! Explicit candidate-level decisions; never a matcher or deletion policy.
use crate::model::{Candidate, Evidence};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs::{File, OpenOptions},
    io::{BufReader, BufWriter, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
enum Verdict {
    Confirmed,
    FalsePositive,
    Uncertain,
}

#[derive(Debug)]
struct Decision {
    pair: usize,
    verdict: Verdict,
    note: String,
}

#[derive(Deserialize)]
struct SavedReview {
    review_schema_version: u32,
    uncopy_version: String,
    source_match_count: usize,
    decisions: Vec<SavedDecision>,
    #[serde(default)]
    pairs: Vec<SavedPair>,
}

#[derive(Deserialize)]
struct SavedDecision {
    match_index: usize,
    verdict: Verdict,
    note: String,
    left: String,
    right: String,
    left_interval: [f64; 2],
    right_interval: [f64; 2],
    transform: String,
    spatial_match: String,
    rate: f64,
    offset_seconds: f64,
    review_score: f64,
    pair_rank: usize,
    mean_rgb_error: f64,
    ambiguous: bool,
    #[serde(default)]
    sampling_hz: Option<u32>,
}

#[derive(Deserialize)]
struct SavedPair {
    left: String,
    right: String,
    intervals: Vec<serde_json::Value>,
    #[serde(default)]
    note: String,
}

fn close(a: f64, b: f64) -> bool {
    a.is_finite() && b.is_finite() && (a - b).abs() <= 1e-8_f64.max(a.abs().max(b.abs()) * 1e-10)
}

impl SavedDecision {
    fn matches(&self, m: &Candidate) -> bool {
        self.left == m.left
            && self.right == m.right
            && self.transform == m.transform
            && self.spatial_match == m.spatial_match
            && self.pair_rank == m.review.pair_rank
            && self.ambiguous == m.ambiguous
            && self.sampling_hz.is_none_or(|hz| hz == m.sampling_hz)
            && [
                (self.left_interval[0], m.left_interval.start_seconds),
                (self.left_interval[1], m.left_interval.end_seconds),
                (self.right_interval[0], m.right_interval.start_seconds),
                (self.right_interval[1], m.right_interval.end_seconds),
                (self.rate, m.rate),
                (self.offset_seconds, m.offset_seconds),
                (self.mean_rgb_error, m.mean_rgb_error),
                (self.review_score, m.review.score),
            ]
            .into_iter()
            .all(|(a, b)| close(a, b))
    }
}

#[derive(Default)]
pub struct ReviewSession {
    entries: BTreeMap<usize, Decision>,
    unrelated: BTreeMap<usize, String>,
    pub dirty: bool,
    pub confirm_clear: bool,
}

impl ReviewSession {
    pub fn len(&self) -> usize {
        self.entries.len() + self.unrelated.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty() && self.unrelated.is_empty()
    }

    pub fn has_pair(&self, pair: usize) -> bool {
        self.unrelated.contains_key(&pair) || self.entries.values().any(|d| d.pair == pair)
    }

    pub fn marker(&self, index: usize) -> &'static str {
        match self.entries.get(&index).map(|d| d.verdict) {
            Some(Verdict::Confirmed) => "[OK] ",
            Some(Verdict::FalsePositive) => "[FP] ",
            Some(Verdict::Uncertain) => "[?] ",
            None => "",
        }
    }

    pub fn is_unrelated(&self, pair: usize) -> bool {
        self.unrelated.contains_key(&pair)
    }

    fn set_unrelated(&mut self, pair: usize) -> bool {
        if self
            .entries
            .values()
            .any(|d| d.pair == pair && d.verdict == Verdict::Confirmed)
        {
            return false;
        }
        self.unrelated.entry(pair).or_default();
        self.dirty = true;
        true
    }

    pub fn show_pair(&mut self, ui: &mut egui::Ui, pair: usize) {
        ui.strong("Whole-pair review");
        ui.small("Only mark unrelated if neither video shares any footage with the other.");
        let conflict = self
            .entries
            .values()
            .any(|d| d.pair == pair && d.verdict == Verdict::Confirmed);
        if self.is_unrelated(pair) {
            ui.horizontal(|ui| {
                ui.colored_label(
                    egui::Color32::from_rgb(240, 150, 100),
                    "Unrelated pair — all candidates rejected by reviewer",
                );
                if ui.button("Undo pair label").clicked() {
                    self.unrelated.remove(&pair);
                    self.dirty = !self.is_empty();
                }
            });
            if let Some(note) = self.unrelated.get_mut(&pair)
                && ui.text_edit_singleline(note).changed()
            {
                self.dirty = true;
            }
        } else if ui
            .add_enabled(!conflict, egui::Button::new("Mark entire pair unrelated"))
            .on_hover_text("Explicit negative label: no shared footage anywhere in this pair.")
            .clicked()
        {
            self.set_unrelated(pair);
        }
        if conflict {
            ui.small("Clear confirmed alignments before labeling this pair unrelated.");
        }
    }

    fn set(&mut self, pair: usize, index: usize, verdict: Verdict) {
        if verdict == Verdict::Confirmed && self.is_unrelated(pair) {
            return;
        }
        self.entries
            .entry(index)
            .and_modify(|d| d.verdict = verdict)
            .or_insert(Decision {
                pair,
                verdict,
                note: String::new(),
            });
        self.dirty = true;
    }

    pub fn show(&mut self, ui: &mut egui::Ui, pair: usize, index: usize) {
        ui.heading("Review decision");
        ui.small("Applies to this alignment only, not the whole file pair or group.");
        let selected = self.entries.get(&index).map(|d| d.verdict);
        ui.horizontal_wrapped(|ui| {
            for (verdict, label) in [
                (Verdict::Confirmed, "Confirmed match"),
                (Verdict::FalsePositive, "False positive"),
                (Verdict::Uncertain, "Uncertain"),
            ] {
                if ui
                    .add_enabled(
                        verdict != Verdict::Confirmed || !self.is_unrelated(pair),
                        egui::Button::new(label).selected(selected == Some(verdict)),
                    )
                    .clicked()
                {
                    self.set(pair, index, verdict);
                }
            }
            if ui.button("Unreviewed").clicked() && self.entries.remove(&index).is_some() {
                self.dirty = !self.is_empty();
            }
        });
        if let Some(d) = self.entries.get_mut(&index)
            && ui
                .add(
                    egui::TextEdit::multiline(&mut d.note)
                        .hint_text("Optional reason or observation")
                        .desired_rows(2),
                )
                .changed()
        {
            self.dirty = true;
        }
        ui.small("Export decisions to save them, and import the saved JSON to resume a review.");
    }

    pub fn clear_dialog(&mut self, ctx: &egui::Context) {
        if self.confirm_clear {
            egui::Window::new("Clear review decisions?")
                .collapsible(false)
                .resizable(false)
                .show(ctx, |ui| {
                    ui.label("Clear all annotations from this session? Existing exported files are not changed.");
                    ui.horizontal(|ui| {
                        if ui.button("Cancel").clicked() {
                            self.confirm_clear = false;
                        }
                        if ui.button("Clear all").clicked() {
                            self.entries.clear();
                            self.unrelated.clear();
                            self.dirty = false;
                            self.confirm_clear = false;
                        }
                    });
                });
        }
    }

    /// Validate every entry before replacing the current session. The old
    /// source_report path is deliberately ignored: reports can be relocated.
    pub fn import(&mut self, path: &Path, evidence: &Evidence) -> Result<(), String> {
        if self.dirty {
            return Err("Export or clear unsaved decisions before importing.".into());
        }
        let file = File::open(path).map_err(|e| e.to_string())?;
        let saved: SavedReview =
            serde_json::from_reader(BufReader::new(file)).map_err(|e| e.to_string())?;
        let restored = Self::restore(saved, evidence)?;
        *self = restored;
        Ok(())
    }

    fn restore(saved: SavedReview, evidence: &Evidence) -> Result<Self, String> {
        if saved.review_schema_version != 1
            || saved.uncopy_version != evidence.version
            || saved.source_match_count != evidence.matches.len()
        {
            return Err("Review schema, report version or match count differs.".into());
        }
        let pair_ids: BTreeMap<_, _> = evidence
            .pairs
            .iter()
            .enumerate()
            .map(|(i, p)| ((p.left.as_str(), p.right.as_str()), i))
            .collect();
        let mut restored = Self::default();
        for d in saved.decisions {
            let index = d.match_index;
            let candidate = evidence
                .matches
                .get(index)
                .filter(|m| d.matches(m))
                .ok_or_else(|| format!("Review does not match alignment #{index} (zero-based)."))?;
            let pair = *pair_ids
                .get(&(candidate.left.as_str(), candidate.right.as_str()))
                .ok_or("Reviewed alignment has no pair.")?;
            if restored
                .entries
                .insert(
                    index,
                    Decision {
                        pair,
                        verdict: d.verdict,
                        note: d.note,
                    },
                )
                .is_some()
            {
                return Err(format!("Duplicate decision for alignment #{index}."));
            }
        }
        for p in saved.pairs {
            if !p.intervals.is_empty() {
                return Err("Only explicit negative pair labels can be imported.".into());
            }
            let pair = *pair_ids
                .get(&(p.left.as_str(), p.right.as_str()))
                .ok_or("Reviewed pair is not present in the report.")?;
            if restored.unrelated.contains_key(&pair) || !restored.set_unrelated(pair) {
                return Err("Duplicate or conflicting negative pair label.".into());
            }
            restored.unrelated.insert(pair, p.note);
        }
        restored.dirty = false;
        Ok(restored)
    }

    pub fn export(
        &mut self,
        path: &Path,
        source: &Path,
        evidence: &Evidence,
    ) -> Result<(), String> {
        let records = self
            .entries
            .iter()
            .map(|(&index, d)| {
                let candidate = &evidence.matches[index];
                record(index, d, candidate)
            })
            .collect::<Vec<_>>();
        let pairs = self
            .unrelated
            .iter()
            .map(|(&i, note)| {
                let pair = &evidence.pairs[i];
                serde_json::json!({
                    "left": pair.left,
                    "right": pair.right,
                    "stratum": "hard-negative",
                    "intervals": [],
                    "note": note
                })
            })
            .collect::<Vec<_>>();
        let diagnostics = self
            .unrelated
            .keys()
            .map(|&i| {
                let pair = &evidence.pairs[i];
                let mut representatives: Vec<_> =
                    pair.groups.iter().map(|g| g.representative).collect();
                representatives
                    .sort_unstable_by_key(|&j| (evidence.matches[j].review.pair_rank, j));
                let samples: Vec<_> = representatives
                    .into_iter()
                    .take(20)
                    .map(|j| {
                        record(
                            j,
                            &Decision {
                                pair: i,
                                verdict: Verdict::FalsePositive,
                                note: String::new(),
                            },
                            &evidence.matches[j],
                        )
                    })
                    .collect();
                serde_json::json!({
                    "left": pair.left,
                    "right": pair.right,
                    "candidate_count": pair.count,
                    "group_count": pair.groups.len(),
                    "representative_samples": samples
                })
            })
            .collect::<Vec<_>>();
        let doc = serde_json::json!({
            "review_schema_version": 1,
            "source_report": source.to_string_lossy(),
            "uncopy_version": evidence.version,
            "source_match_count": evidence.matches.len(),
            "scope": "explicit_pair_negatives_and_individual_alignments",
            "schema_version": 1,
            "pairs": pairs,
            "negative_pair_diagnostics": diagnostics,
            "decisions": records
        });
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|e| format!("Could not create review export: {e}"))?;
        let mut writer = BufWriter::new(file);
        serde_json::to_writer_pretty(&mut writer, &doc).map_err(|e| e.to_string())?;
        writer.write_all(b"\n").map_err(|e| e.to_string())?;
        writer.flush().map_err(|e| e.to_string())?;
        self.dirty = false;
        Ok(())
    }
}

fn record(index: usize, d: &Decision, m: &Candidate) -> serde_json::Value {
    serde_json::json!({
        "match_index": index,
        "verdict": d.verdict,
        "note": d.note,
        "left": m.left,
        "right": m.right,
        "left_interval": [m.left_interval.start_seconds, m.left_interval.end_seconds],
        "right_interval": [m.right_interval.start_seconds, m.right_interval.end_seconds],
        "transform": m.transform,
        "spatial_match": m.spatial_match,
        "rate": m.rate,
        "offset_seconds": m.offset_seconds,
        "review_score": m.review.score,
        "pair_rank": m.review.pair_rank,
        "mean_rgb_error": m.mean_rgb_error,
        "ambiguous": m.ambiguous,
        "sampling_hz": m.sampling_hz,
        "motion": m.motion,
        "higher_scored_overlap": m.review.higher_scored_overlap
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture() -> Evidence {
        let candidate: Candidate = serde_json::from_value(serde_json::json!({
            "left": "a.mp4",
            "right": "b.mp4",
            "left_interval": {"start_seconds": 1.0, "end_seconds": 2.0, "coverage": 0.1},
            "right_interval": {"start_seconds": 3.0, "end_seconds": 4.0, "coverage": 0.1},
            "transform": "Identity",
            "relationship": "SharedMaterial",
            "spatial_match": "FullFrame",
            "sampling_hz": 8,
            "rate": 1.0,
            "offset_seconds": 2.0,
            "mean_rgb_error": 3.0,
            "ambiguous": false,
            "review": {"pair_rank": 1, "score": 2.0, "higher_scored_overlap": false}
        }))
        .unwrap();
        Evidence {
            version: "test".into(),
            hz: 8,
            videos: Default::default(),
            source_blake3: Default::default(),
            incomplete: Default::default(),
            matches: vec![candidate],
            pairs: vec![crate::model::Pair {
                left: "a.mp4".into(),
                right: "b.mp4".into(),
                groups: vec![],
                count: 1,
                search: String::new(),
            }],
            suppressed_lookups: 0,
            suppressed_rate_groups: 0,
            withheld_fine_motion_runs: 0,
            crop_adaptive: None,
            group_count: 0,
        }
    }

    fn old_export(e: &Evidence) -> serde_json::Value {
        let mut decision = record(
            0,
            &Decision {
                pair: 0,
                verdict: Verdict::FalsePositive,
                note: "Keep my note".into(),
            },
            &e.matches[0],
        );
        decision.as_object_mut().unwrap().remove("sampling_hz");
        serde_json::json!({
            "review_schema_version": 1,
            "uncopy_version": "test",
            "source_match_count": 1,
            "source_report": "old/location/evidence.json",
            "decisions": [decision]
        })
    }

    #[test]
    fn restores_legacy_export_after_report_moves() {
        let e = fixture();
        let saved = serde_json::from_value(old_export(&e)).unwrap();
        let restored = ReviewSession::restore(saved, &e).unwrap();
        assert_eq!(restored.len(), 1);
        assert_eq!(restored.marker(0), "[FP] ");
        assert_eq!(restored.entries[&0].note, "Keep my note");
        assert!(!restored.dirty);
    }

    #[test]
    fn rejects_mismatched_alignment_and_duplicate_decisions() {
        let e = fixture();
        let mut doc = old_export(&e);
        doc["decisions"][0]["offset_seconds"] = serde_json::json!(99.0);
        assert!(ReviewSession::restore(serde_json::from_value(doc).unwrap(), &e).is_err());
        let mut doc = old_export(&e);
        let duplicate = doc["decisions"][0].clone();
        doc["decisions"].as_array_mut().unwrap().push(duplicate);
        assert!(ReviewSession::restore(serde_json::from_value(doc).unwrap(), &e).is_err());
    }

    #[test]
    fn restores_negative_pair_and_rejects_conflict() {
        let e = fixture();
        let mut doc = old_export(&e);
        doc["pairs"] = serde_json::json!([{
            "left": "a.mp4", "right": "b.mp4", "intervals": [], "note": "Unrelated"
        }]);
        let restored =
            ReviewSession::restore(serde_json::from_value(doc.clone()).unwrap(), &e).unwrap();
        assert_eq!(restored.len(), 2);
        assert!(restored.is_unrelated(0));
        assert_eq!(restored.unrelated[&0], "Unrelated");
        assert!(!restored.dirty);
        doc["decisions"][0]["verdict"] = serde_json::json!("confirmed");
        assert!(ReviewSession::restore(serde_json::from_value(doc).unwrap(), &e).is_err());
    }

    #[test]
    fn unrelated_pair_cannot_conflict_with_confirmed_alignment() {
        let mut session = ReviewSession::default();
        session.set(2, 10, Verdict::Confirmed);
        assert!(!session.set_unrelated(2));
        assert!(session.set_unrelated(3));
        session.set(3, 11, Verdict::Confirmed);
        assert!(!session.entries.contains_key(&11));
        session.set(3, 11, Verdict::FalsePositive);
        assert!(session.has_pair(3));
        assert!(session.is_unrelated(3));
        assert_eq!(session.len(), 3);
    }

    #[test]
    fn changing_decisions_keeps_one_entry_and_note() {
        let mut session = ReviewSession::default();
        session.set(2, 10, Verdict::Uncertain);
        session.entries.get_mut(&10).unwrap().note = "repeated intro".into();
        session.set(2, 10, Verdict::FalsePositive);
        assert_eq!(session.len(), 1);
        assert!(session.has_pair(2));
        assert!(!session.has_pair(3));
        assert_eq!(session.marker(10), "[FP] ");
        assert_eq!(session.entries[&10].note, "repeated intro");
        assert!(session.dirty);
    }
}
