use eframe::egui::{self, Color32, CornerRadius, Stroke};

pub const ACCENT_GREEN: Color32 = Color32::from_rgb(35, 138, 82);
pub const ACCENT_BLUE: Color32 = Color32::from_rgb(44, 114, 186);
pub const TEXT_OK: Color32 = Color32::from_rgb(105, 215, 135);
pub const TEXT_WARN: Color32 = Color32::from_rgb(245, 190, 80);
pub const TEXT_ERR: Color32 = Color32::from_rgb(235, 100, 100);
pub const TEXT_INFO: Color32 = Color32::from_rgb(120, 195, 235);
pub const TEXT_MUTED: Color32 = Color32::from_rgb(155, 162, 178);
pub const CARD_BG: Color32 = Color32::from_rgb(26, 30, 40);
pub const CARD_BORDER: Color32 = Color32::from_rgb(48, 55, 72);

pub fn aplicar_tema(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    style.spacing.item_spacing = egui::vec2(8.0, 7.0);
    style.spacing.button_padding = egui::vec2(10.0, 6.0);

    let mut visuals = egui::Visuals::dark();
    visuals.window_fill = Color32::from_rgb(18, 20, 26);
    visuals.panel_fill = Color32::from_rgb(20, 23, 30);
    visuals.extreme_bg_color = Color32::from_rgb(14, 16, 21);
    visuals.widgets.noninteractive.bg_fill = CARD_BG;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, CARD_BORDER);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(6);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(38, 43, 56);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(6);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(52, 60, 78);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(6);
    visuals.widgets.active.bg_fill = Color32::from_rgb(64, 74, 96);
    visuals.widgets.active.corner_radius = CornerRadius::same(6);
    visuals.selection.bg_fill = ACCENT_BLUE;

    style.visuals = visuals;
    ctx.set_style(style);
}

pub fn color_accion(accion: &str) -> Color32 {
    if accion.starts_with("ERROR") || accion == "EN_USO" || accion == "eliminar_basura" {
        TEXT_ERR
    } else if matches!(
        accion,
        "clasificar" | "clasificar_carpeta" | "ordenar_documentos" | "MOVER" | "REVERTIR"
    ) {
        TEXT_OK
    } else if matches!(
        accion,
        "renombrar" | "duplicado_exacto" | "cuarentena_vacio" | "reubicar"
    ) {
        TEXT_WARN
    } else {
        TEXT_MUTED
    }
}
