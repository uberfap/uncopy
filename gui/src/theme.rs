use eframe::egui;

pub fn configure_style(ctx: &egui::Context) {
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

