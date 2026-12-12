use crate::model::Interval;
use eframe::egui;

pub fn filename(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

pub fn timeline(ui: &mut egui::Ui, duration: f64, interval: Interval) {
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

pub fn metric(ui: &mut egui::Ui, label: &str, value: usize) {
    egui::Frame::new()
        .fill(ui.visuals().faint_bg_color)
        .corner_radius(8)
        .inner_margin(10)
        .show(ui, |ui| {
            ui.label(egui::RichText::new(value.to_string()).size(20.0).strong());
            ui.small(label);
        });
}
