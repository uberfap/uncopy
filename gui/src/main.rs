#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod model;

use eframe::egui;
use model::{Evidence, Interval};
use std::{
    path::PathBuf,
    sync::mpsc::{self, Receiver},
};

#[derive(Default)]
struct App {
    evidence: Option<Evidence>,
    loading: Option<Receiver<Result<Evidence, String>>>,
    source: Option<PathBuf>,
    error: Option<String>,
    filter: String,
    pair: usize,
    group: usize,
    member: usize,
}

impl App {
    fn open(&mut self, path: PathBuf, ctx: &egui::Context) {
        if self.loading.is_some() {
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

fn filename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn timeline(ui: &mut egui::Ui, duration: f64, interval: Interval) {
    let (rect, _) = ui.allocate_exact_size(
        egui::vec2(ui.available_width().max(40.0), 22.0),
        egui::Sense::hover(),
    );
    let painter = ui.painter();
    painter.rect_filled(rect, 4.0, ui.visuals().widgets.inactive.bg_fill);
    let x = |s: f64| rect.left() + rect.width() * (s / duration).clamp(0.0, 1.0) as f32;
    let selected = egui::Rect::from_min_max(
        egui::pos2(x(interval.start_seconds), rect.top() + 2.0),
        egui::pos2(x(interval.end_seconds), rect.bottom() - 2.0),
    );
    painter.rect_filled(selected, 3.0, ui.visuals().selection.bg_fill);
    ui.label(format!(
        "{:.3}–{:.3} s / {:.3} s  ({:.1}% coverage)",
        interval.start_seconds,
        interval.end_seconds,
        duration,
        interval.coverage * 100.0
    ));
}

impl eframe::App for App {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll();
        if self.loading.is_none() {
            let drop = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
            if let Some(path) = drop {
                self.open(path, ctx);
            }
        }
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading("uncopy");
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
                ui.label("Read-only evidence review");
                if self.loading.is_some() {
                    ui.spinner();
                    ui.label("Loading and grouping…");
                }
            });
            if let Some(path) = &self.source {
                ui.small(path.display().to_string());
            }
            if let Some(e) = &self.evidence {
                ui.label(format!(
                    "Report {} · {} Hz · {} videos · {} pairs · {} groups · {} candidates",
                    e.version,
                    e.hz,
                    e.videos.len(),
                    e.pairs.len(),
                    e.group_count,
                    e.matches.len()
                ));
                if !e.incomplete.is_empty()
                    || e.suppressed_lookups > 0
                    || e.suppressed_rate_groups > 0
                {
                    ui.colored_label(
                        egui::Color32::from_rgb(220, 150, 45),
                        format!(
                            "Incomplete evidence: {} affected inputs; {} suppressed lookups; {} suppressed rate groups",
                            e.incomplete.len(),
                            e.suppressed_lookups,
                            e.suppressed_rate_groups
                        ),
                    );
                }
            }
        });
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
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.heading("Direct file pairs");
                ui.text_edit_singleline(&mut self.filter);
                let filter = self.filter.to_lowercase();
                let visible: Vec<_> = e
                    .pairs
                    .iter()
                    .enumerate()
                    .filter(|(_, p)| p.search.contains(&filter))
                    .map(|(i, _)| i)
                    .collect();
                ui.small(format!("{} pairs", visible.len()));
                egui::ScrollArea::vertical().show_rows(ui, 48.0, visible.len(), |ui, rows| {
                    for row in rows {
                        let i = visible[row];
                        let p = &e.pairs[i];
                        let label = format!(
                            "{} ↔ {}\n{} groups · {} candidates",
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
            .default_width(250.0)
            .show(ctx, |ui| {
                ui.heading("Review groups");
                ui.small("Connected alternatives, not confirmed duplicates");
                egui::ScrollArea::vertical()
                    .id_salt("group-list")
                    .max_height(ui.available_height() * 0.45)
                    .show_rows(ui, 28.0, pair.groups.len(), |ui, rows| {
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
                        24.0,
                        g.members.len(),
                        |ui, rows| {
                            for i in rows {
                                let m = &e.matches[g.members[i]];
                                if ui
                                    .selectable_label(
                                        self.member == i,
                                        format!(
                                            "#{} · {:.3} · {}",
                                            m.review.pair_rank, m.review.score, m.transform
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
                for (title, path, interval) in [
                    ("Left source", &m.left, m.left_interval),
                    ("Right source", &m.right, m.right_interval),
                ] {
                    ui.separator();
                    ui.strong(title);
                    ui.label(path);
                    if e.incomplete.contains(path) {
                        ui.colored_label(
                            egui::Color32::from_rgb(220, 150, 45),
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

fn main() -> eframe::Result<()> {
    let initial = std::env::args_os().nth(1).map(PathBuf::from);
    eframe::run_native(
        "Uncopy — Evidence review",
        eframe::NativeOptions {
            viewport: egui::ViewportBuilder::default()
                .with_inner_size([1280.0, 800.0])
                .with_min_inner_size([800.0, 480.0]),
            ..Default::default()
        },
        Box::new(move |cc| {
            let mut app = App::default();
            if let Some(path) = initial {
                app.open(path, &cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
}
