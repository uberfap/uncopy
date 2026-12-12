//! Explicit candidate-level decisions; never a matcher or deletion policy.
use crate::model::{Candidate, Evidence};
use eframe::egui;
use serde::Serialize;
use std::{
    collections::BTreeMap,
    fs::OpenOptions,
    io::{BufWriter, Write},
    path::Path,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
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

#[derive(Default)]
pub struct ReviewSession {
    entries: BTreeMap<usize, Decision>,
    pub dirty: bool,
    pub confirm_clear: bool,
}

impl ReviewSession {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn has_pair(&self, pair: usize) -> bool {
        self.entries.values().any(|d| d.pair == pair)
    }

    pub fn marker(&self, index: usize) -> &'static str {
        match self.entries.get(&index).map(|d| d.verdict) {
            Some(Verdict::Confirmed) => "[OK] ",
            Some(Verdict::FalsePositive) => "[FP] ",
            Some(Verdict::Uncertain) => "[?] ",
            None => "",
        }
    }

    fn set(&mut self, pair: usize, index: usize, verdict: Verdict) {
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
                    .selectable_label(selected == Some(verdict), label)
                    .clicked()
                {
                    self.set(pair, index, verdict);
                }
            }
            if ui.button("Unreviewed").clicked() && self.entries.remove(&index).is_some() {
                self.dirty = !self.entries.is_empty();
            }
        });
        if let Some(d) = self.entries.get_mut(&index) {
            if ui
                .add(
                    egui::TextEdit::multiline(&mut d.note)
                        .hint_text("Optional reason or observation")
                        .desired_rows(2),
                )
                .changed()
            {
                self.dirty = true;
            }
        }
        ui.small("Decisions are local session annotations. Export them to save; source evidence stays unchanged.");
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
                            self.dirty = false;
                            self.confirm_clear = false;
                        }
                    });
                });
        }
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
        let doc = serde_json::json!({
            "review_schema_version": 1,
            "source_report": source.to_string_lossy(),
            "uncopy_version": evidence.version,
            "source_match_count": evidence.matches.len(),
            "scope": "individual_alignment_only",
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
        "ambiguous": m.ambiguous
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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
