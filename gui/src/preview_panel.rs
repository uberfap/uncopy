use crate::{model, preview};
use eframe::egui;
use std::sync::mpsc::{self, Receiver};

#[derive(Default)]
pub struct Preview {
    selected: Option<usize>,
    discard_pending: bool,
    time: f64,
    pending: Option<Receiver<(preview::Request, preview::Frames)>>,
    shown: Option<preview::Request>,
    left: Option<Result<egui::TextureHandle, String>>,
    right: Option<Result<egui::TextureHandle, String>>,
}

impl Preview {
    pub fn reset(&mut self) {
        self.selected = None;
        self.discard_pending = self.pending.is_some();
        self.shown = None;
        self.left = None;
        self.right = None;
        // Keep a pending receiver so switching reports cannot spawn more workers.
    }

    pub fn poll(&mut self, ctx: &egui::Context) {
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

    pub fn show(&mut self, ui: &mut egui::Ui, index: usize, m: &model::Candidate) {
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

