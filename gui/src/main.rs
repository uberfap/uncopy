#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod model;
mod preview;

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
    preview: Preview,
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
        self.preview.reset();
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

#[derive(Default)]
struct Preview {
    selected: Option<usize>,
    discard_pending: bool,
    time: f64,
    pending: Option<Receiver<(preview::Request, preview::Frames)>>,
    shown: Option<preview::Request>,
    left: Option<Result<egui::TextureHandle, String>>,
    right: Option<Result<egui::TextureHandle, String>>,
}

impl Preview {
    fn reset(&mut self) {
        self.selected = None;
        self.discard_pending = self.pending.is_some();
        self.shown = None;
        self.left = None;
        self.right = None;
        // Keep a pending receiver so switching reports cannot spawn more workers.
    }

    fn poll(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.pending else {
            return;
        };
        match rx.try_recv() {
            Ok((request, (left, right))) => {
                self.pending = None;
                if !self.discard_pending && self.selected == Some(request.index) {
                    self.left = Some(left.map(|data| preview::texture(ctx, "left-frame", &data)));
                    self.right =
                        Some(right.map(|data| preview::texture(ctx, "right-frame", &data)));
                    self.shown = Some(request);
                }
            }
            Err(mpsc::TryRecvError::Disconnected) => self.pending = None,
            Err(mpsc::TryRecvError::Empty) => {}
        }
    }

    fn show(&mut self, ui: &mut egui::Ui, index: usize, m: &model::Candidate) {
        let Some((start, end)) =
            preview::bounds(m.left_interval, m.right_interval, m.rate, m.offset_seconds)
        else {
            ui.label("The reported time map has no common preview range.");
            return;
        };
        if self.selected != Some(index) {
            self.reset();
            self.selected = Some(index);
            self.time = (start + end) / 2.0;
        }
        // A report replacement may reuse an index. Require matching paths and
        // discard frames while switching rather than mislabeling a preview.
        self.poll(ui.ctx());
        if self
            .shown
            .as_ref()
            .is_some_and(|r| r.left != m.left || r.right != m.right)
        {
            self.shown = None;
            self.left = None;
            self.right = None;
        }
        ui.columns(2, |cols| {
            for (col, title, result) in [
                (0, "LEFT SOURCE", &self.left),
                (1, "RIGHT SOURCE", &self.right),
            ] {
                let ui = &mut cols[col];
                ui.small(title);
                let width = ui.available_width().max(40.0);
                if let Some(Ok(texture)) = result {
                    ui.add(
                        egui::Image::new(texture)
                            .fit_to_exact_size(egui::vec2(width, width * 9.0 / 16.0)),
                    );
                } else {
                    let (rect, _) = ui.allocate_exact_size(
                        egui::vec2(width, width * 9.0 / 16.0),
                        egui::Sense::hover(),
                    );
                    ui.painter()
                        .rect_filled(rect, 8.0, egui::Color32::from_rgb(12, 16, 23));
                    ui.painter().text(
                        rect.center(),
                        egui::Align2::CENTER_CENTER,
                        "Frame preview",
                        egui::FontId::proportional(14.0),
                        egui::Color32::GRAY,
                    );
                    if let Some(Err(error)) = result {
                        ui.colored_label(egui::Color32::from_rgb(238, 166, 87), error);
                    }
                }
            }
        });
        if let Some(request) = &self.shown {
            ui.small(format!(
                "Displayed: left {:.3}s · right {:.3}s",
                request.left_time, request.right_time
            ));
        }
        // Do not request exactly the exclusive end of an interval.
        let last = (end - 0.000001).max(start);
        self.time = self.time.clamp(start, last);
        ui.add(
            egui::Slider::new(&mut self.time, start..=last)
                .text("Left time")
                .suffix(" s"),
        );
        let target = self.time.mul_add(m.rate, m.offset_seconds).max(0.0);
        ui.horizontal(|ui| {
            if ui
                .add_enabled(
                    self.pending.is_none(),
                    egui::Button::new("Load aligned frames"),
                )
                .clicked()
            {
                self.discard_pending = false;
                self.pending = Some(preview::start(
                    preview::Request {
                        index,
                        left: m.left.clone(),
                        right: m.right.clone(),
                        left_time: self.time,
                        right_time: target,
                    },
                    ui.ctx(),
                ));
            }
            ui.small(format!("Right: {target:.3}s"));
            if self.pending.is_some() {
                ui.spinner();
            }
        });
        ui.small("Raw displayed frames · approximate FFmpeg seeks · no spatial correction yet");
    }
}

fn configure_style(ctx: &egui::Context) {
    use egui::{Color32, FontFamily, FontId, TextStyle};
    let mut style = (*ctx.style()).clone();
    style.visuals = egui::Visuals::dark();
    style.visuals.panel_fill = Color32::from_rgb(20, 25, 34);
    style.visuals.window_fill = Color32::from_rgb(25, 31, 42);
    style.visuals.extreme_bg_color = Color32::from_rgb(12, 16, 23);
    style.visuals.faint_bg_color = Color32::from_rgb(30, 37, 49);
    style.visuals.selection.bg_fill = Color32::from_rgb(40, 100, 145);
    style.visuals.widgets.inactive.bg_fill = Color32::from_rgb(35, 44, 58);
    style.visuals.widgets.hovered.bg_fill = Color32::from_rgb(49, 65, 84);
    style.visuals.widgets.active.bg_fill = Color32::from_rgb(41, 101, 146);
    style.spacing.item_spacing = egui::vec2(10.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.text_styles.insert(
        TextStyle::Heading,
        FontId::new(23.0, FontFamily::Proportional),
    );
    style
        .text_styles
        .insert(TextStyle::Body, FontId::new(14.0, FontFamily::Proportional));
    style.text_styles.insert(
        TextStyle::Button,
        FontId::new(14.0, FontFamily::Proportional),
    );
    ctx.set_style(style);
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
        self.preview.poll(ctx);
        if self.loading.is_none() {
            let drop = ctx.input(|i| i.raw.dropped_files.iter().find_map(|f| f.path.clone()));
            if let Some(path) = drop {
                self.open(path, ctx);
            }
        }
        egui::TopBottomPanel::top("toolbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("uncopy").size(26.0).strong().color(egui::Color32::from_rgb(104, 210, 218)));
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
                egui::ScrollArea::vertical().show_rows(ui, 54.0, visible.len(), |ui, rows| {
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
                ui.add_space(6.0);
                self.preview.show(ui, index, m);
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
            configure_style(&cc.egui_ctx);
            let mut app = App::default();
            if let Some(path) = initial {
                app.open(path, &cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
}
