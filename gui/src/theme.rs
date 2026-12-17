use eframe::egui;

// Keep the legacy native reviewer aligned with the primary desktop palette.
// CSS source of truth: docs/assets/theme.css.
pub fn accent(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(238, 238, 238)
    } else {
        egui::Color32::from_rgb(23, 23, 23)
    }
}

pub fn warning(dark: bool) -> egui::Color32 {
    if dark {
        egui::Color32::from_rgb(255, 198, 138)
    } else {
        egui::Color32::from_rgb(140, 65, 8)
    }
}

pub fn configure_style(ctx: &egui::Context) {
    use egui::{Color32, FontFamily, FontId, TextStyle};
    let mut style = (*ctx.style()).clone();
    let dark = style.visuals.dark_mode;
    let (bg, side, line, tint) = if dark {
        (
            Color32::from_rgb(17, 17, 17),
            Color32::from_rgb(27, 27, 27),
            Color32::from_rgb(55, 55, 55),
            Color32::from_rgb(37, 37, 37),
        )
    } else {
        (
            Color32::WHITE,
            Color32::from_rgb(246, 246, 246),
            Color32::from_rgb(222, 222, 222),
            Color32::from_rgb(238, 238, 238),
        )
    };
    style.visuals = if dark {
        egui::Visuals::dark()
    } else {
        egui::Visuals::light()
    };
    style.visuals.panel_fill = bg;
    style.visuals.window_fill = side;
    style.visuals.extreme_bg_color = bg;
    style.visuals.faint_bg_color = side;
    style.visuals.hyperlink_color = accent(dark);
    style.visuals.selection.bg_fill = tint;
    style.visuals.selection.stroke.color = accent(dark);
    style.visuals.widgets.inactive.bg_fill = side;
    style.visuals.widgets.inactive.bg_stroke.color = line;
    style.visuals.widgets.hovered.bg_fill = line;
    style.visuals.widgets.active.bg_fill = tint;
    style.visuals.widgets.active.bg_stroke.color = accent(dark);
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
