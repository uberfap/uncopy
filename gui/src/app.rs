use crate::{
    model::{self, Evidence},
    preview_panel::Preview,
    reviews::ReviewSession,
    widgets::{filename, metric, timeline},
};
use eframe::egui;
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};

#[derive(Default)]
pub struct App {
    evidence: Option<Evidence>,
    loading: Option<Receiver<Result<Evidence, String>>>,
    source: Option<PathBuf>,
    error: Option<String>,
    filter: String,
    pair: usize,
    group: usize,
    member: usize,
    preview: Preview,
    reviews: ReviewSession,
    review_filter: bool,
    export_status: Option<String>,
}

impl App {
    pub fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.loading.is_some() {
            return;
        }
        if self.reviews.dirty {
            self.export_status =
                Some("Export or clear unsaved decisions before opening another report.".into());
            return;
        }
        let (tx, rx) = mpsc::channel();
        let wake = ctx.clone();
        let input = path.clone();
        std::thread::spawn(move || {
            let _ = tx.send(model::load(&input));
            wake.request_repaint();
        });
        self.source = Some(path);
        self.loading = Some(rx);
        self.evidence = None;
        self.error = None;
        self.filter.clear();
        self.pair = 0;
        self.group = 0;
        self.member = 0;
        self.preview.reset();
        self.reviews = ReviewSession::default();
        self.review_filter = false;
        self.export_status = None;
    }

    fn poll(&mut self) {
        if let Some(rx) = &self.loading {
            match rx.try_recv() {
                Ok(result) => {
                    self.loading = None;
                    match result {
                        Ok(e) => self.evidence = Some(e),
                        Err(e) => self.error = Some(e),
                    }
                }
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.loading = None;
                    self.error = Some("Report loader stopped unexpectedly.".into());
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
    }
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        self.preview.poll(ctx);
        if ctx.input(|i| i.viewport().close_requested()) && self.reviews.dirty {
            ctx.send_viewport_cmd(egui::ViewportCommand::CancelClose);
            self.export_status =
                Some("Export unsaved decisions or clear them before closing.".into());
        }
        if self.loading.is_none() {
            let drop = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
            if let Some(path) = drop {
                self.open(path, ctx);
            }
        }
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("uncopy").size(26.0).strong().color(crate::theme::accent(ui.visuals().dark_mode)));
                ui.separator();
                if ui
                    .add_enabled(self.loading.is_none(), egui::Button::new("Open report…"))
                    .clicked()
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Uncopy JSON evidence", &["json"])
                        .pick_file()
                {
                    self.open(path, ctx);
                }
                ui.label("Evidence review");
                if ui
                    .add_enabled(
                        self.evidence.is_some() && !self.reviews.dirty,
                        egui::Button::new("Import decisions…"),
                    )
                    .on_hover_text("Restore a saved review for the currently open report")
                    .clicked()
                    && let Some(e) = &self.evidence
                    && let Some(path) = rfd::FileDialog::new()
                        .add_filter("Review JSON", &["json"])
                        .pick_file()
                {
                    match self.reviews.import(&path, e) {
                        Ok(()) => {
                            self.export_status =
                                Some(format!("Restored {} labels.", self.reviews.len()));
                        }
                        Err(error) => self.export_status = Some(error),
                    }
                }
                if !self.reviews.is_empty()
                    && ui.button("Export decisions…").clicked()
                    && let (Some(e), Some(source)) = (&self.evidence, &self.source)
                    && let Some(path) = rfd::FileDialog::new()
                        .set_file_name("uncopy-review.json")
                        .add_filter("Review JSON", &["json"])
                        .save_file()
                {
                    match self.reviews.export(&path, source, e) {
                        Ok(()) => self.export_status = Some(format!("Saved {}", path.display())),
                        Err(error) => self.export_status = Some(error),
                    }
                }
                if self.reviews.dirty {
                    ui.small("Unsaved decisions");
                }
                if !self.reviews.is_empty() && ui.button("Clear decisions…").clicked() {
                    self.reviews.confirm_clear = true;
                }
                if self.loading.is_some() {
                    ui.spinner();
                    ui.label("Loading and grouping…");
                }
            });
            if let Some(status) = &self.export_status {
                ui.label(status);
            }
            if let Some(path) = &self.source {
                ui.small(path.display().to_string());
            }
            if let Some(e) = &self.evidence {
                ui.horizontal_wrapped(|ui| {
                    metric(ui, "Videos", e.videos.len());
                    metric(ui, "Pairs", e.pairs.len());
                    metric(ui, "Groups", e.group_count);
                    metric(ui, "Candidates", e.matches.len());
                    metric(ui, "Labels", self.reviews.len());
                    ui.small(format!("{} · {} Hz", e.version, e.hz));
                });
                if !e.incomplete.is_empty()
                    || e.suppressed_lookups > 0
                    || e.suppressed_rate_groups > 0
                    || e.withheld_fine_motion_runs > 0
                    || e.crop_adaptive.is_some_and(|s|s.limited())
                {
                    ui.colored_label(
                        crate::theme::warning(ui.visuals().dark_mode),
                        format!(
                            "Incomplete evidence: {} affected inputs; {} suppressed lookups; {} suppressed rate groups; {} fine-motion candidate runs withheld{}",
                            e.incomplete.len(),
                            e.suppressed_lookups,
                            e.suppressed_rate_groups,
                            e.withheld_fine_motion_runs,
                            if e.crop_adaptive.is_some_and(|s|s.limited()) {"; adaptive crop search not exhaustive"}else{""}
                        ),
                    );
                }
            }
        });
        self.reviews.clear_dialog(ctx);
        let Some(e) = &self.evidence else {
            egui::CentralPanel::default().show(ctx, |ui| {
                if let Some(error) = &self.error {
                    ui.heading("Could not open report");
                    ui.label(error);
                } else if self.loading.is_none() {
                    ui.heading("Open an Uncopy evidence report");
                    ui.label("Choose a JSON file or drop it onto this window.");
                    ui.label("All processing is local. Source files are never modified.");
                }
            });
            return;
        };
        egui::SidePanel::left("pairs")
            .resizable(true)
            .default_width(275.0)
            .show(ctx, |ui| {
                ui.heading("Library");
                ui.add(
                    egui::TextEdit::singleline(&mut self.filter).hint_text("Search file paths…"),
                );
                let filter = self.filter.to_lowercase();
                let visible: Vec<_> = e
                    .pairs
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.search.contains(&filter))
                    .map(|(i, _)| i)
                    .collect();
                ui.small(format!("{} pairs", visible.len()));
                ui.checkbox(&mut self.review_filter, "Reviewed pairs only");
                let visible: Vec<_> = visible
                    .into_iter()
                    .filter(|&i| !self.review_filter || self.reviews.has_pair(i))
                    .collect();
                egui::ScrollArea::vertical().show_rows(ui, 54.0, visible.len(), |ui, rows| {
                    for row in rows {
                        let i = visible[row];
                        let p = &e.pairs[i];
                        let label = format!(
                            "{}{} ↔ {}\n{} groups · {} candidates",
                            if self.reviews.is_unrelated(i) {
                                "[FP] "
                            } else {
                                ""
                            },
                            filename(&p.left),
                            filename(&p.right),
                            p.groups.len(),
                            p.count
                        );
                        if ui
                            .selectable_label(self.pair == i, label)
                            .on_hover_text(format!("{}\n{}", p.left, p.right))
                            .clicked()
                        {
                            self.pair = i;
                            self.group = 0;
                            self.member = 0;
                        }
                    }
                });
            });
        let Some(pair) = e.pairs.get(self.pair) else {
            egui::CentralPanel::default().show(ctx, |ui| {
                ui.heading("No visual matches");
                ui.label("This does not establish that the library contains no duplicates.");
            });
            return;
        };
        egui::SidePanel::right("groups")
            .resizable(true)
            .default_width(265.0)
            .show(ctx, |ui| {
                ui.heading("Review groups");
                ui.small("Connected alternatives, not confirmed duplicates");
                egui::ScrollArea::vertical()
                    .id_salt("group-list")
                    .max_height(ui.available_height() * 0.45)
                    .show_rows(ui, 32.0, pair.groups.len(), |ui, rows| {
                        for i in rows {
                            let g = &pair.groups[i];
                            if ui
                                .selectable_label(
                                    self.group == i,
                                    format!("Group {} · {} candidates", i + 1, g.members.len()),
                                )
                                .clicked()
                            {
                                self.group = i;
                                self.member = 0;
                            }
                        }
                    });
                ui.separator();
                if let Some(g) = pair.groups.get(self.group) {
                    ui.heading("Ranked candidates");
                    ui.small(format!("{} tied for top rank", g.top_rank_count));
                    egui::ScrollArea::vertical().id_salt("members").show_rows(
                        ui,
                        30.0,
                        g.members.len(),
                        |ui, rows| {
                            for i in rows {
                                let m = &e.matches[g.members[i]];
                                if ui
                                    .selectable_label(
                                        self.member == i,
                                        format!(
                                            "{}#{} · {:.3} · {}",
                                            self.reviews.marker(g.members[i]),
                                            m.review.pair_rank,
                                            m.review.score,
                                            m.transform
                                        ),
                                    )
                                    .clicked()
                                {
                                    self.member = i;
                                }
                            }
                        },
                    );
                }
            });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                let Some(g) = pair.groups.get(self.group) else {
                    return;
                };
                let Some(&index) = g.members.get(self.member) else {
                    return;
                };
                let m = &e.matches[index];
                ui.heading(format!("Alignment #{}", index + 1));
                ui.label(if index == g.representative {
                    "Group representative (heuristic priority)"
                } else {
                    "Alternative hypothesis"
                });
                ui.add_space(6.0);
                self.preview.show(ui, index, m);
                ui.separator();
                self.reviews.show_pair(ui, self.pair);
                ui.separator();
                self.reviews.show(ui, self.pair, index);
                for (title, path, interval) in [
                    ("Left source", &m.left, m.left_interval),
                    ("Right source", &m.right, m.right_interval),
                ] {
                    ui.separator();
                    ui.strong(title);
                    ui.label(path);
                    if e.incomplete.contains(path) {
                        ui.colored_label(
                            crate::theme::warning(ui.visuals().dark_mode),
                            "Incomplete input — coverage is not conclusive",
                        );
                    }
                    timeline(ui, e.videos[path], interval);
                }
                ui.separator();
                egui::Grid::new("details").striped(true).show(ui, |ui| {
                    for (label, value) in [
                        ("Relationship", m.relationship.clone()),
                        ("Transform (left → right)", m.transform.clone()),
                        ("Spatial match", m.spatial_match.clone()),
                        ("Sampling", format!("{} Hz", m.sampling_hz)),
                        (
                            "Time map",
                            format!("right = {:.5} × left + {:.3}s", m.rate, m.offset_seconds),
                        ),
                        ("Mean RGB error", format!("{:.3}/255", m.mean_rgb_error)),
                        ("Review score", format!("{:.3}", m.review.score)),
                        ("Ambiguous", m.ambiguous.to_string()),
                        (
                            "Higher-scored overlap",
                            m.review.higher_scored_overlap.to_string(),
                        ),
                    ] {
                        ui.label(label);
                        ui.label(value);
                        ui.end_row();
                    }
                });
                ui.separator();
                ui.small("Scores are not confidence probabilities. No deletion safety is implied.");
            });
        });
    }
}
