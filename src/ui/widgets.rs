use crate::core::common::{MovimientoPlaneado, ResumenEjecucion};
use crate::ui::theme::{
    color_accion, ACCENT_GREEN, CARD_BG, CARD_BORDER, TEXT_ERR, TEXT_MUTED, TEXT_OK, TEXT_WARN,
};
use chrono::NaiveDateTime;
use eframe::egui::{self, Color32, CornerRadius, Stroke};
use egui_extras::{Column, TableBuilder};

pub fn plural(n: usize, singular: &str, plural_str: &str) -> String {
    if n == 1 {
        format!("1 {}", singular)
    } else {
        format!("{} {}", n, plural_str)
    }
}

pub fn formatear_fecha_corta(iso: &str) -> String {
    if let Ok(dt) = NaiveDateTime::parse_from_str(iso.trim(), "%Y-%m-%dT%H:%M:%S") {
        return dt.format("%d/%m/%Y %H:%M").to_string();
    }
    iso.to_string()
}

pub fn card_frame() -> egui::Frame {
    egui::Frame::new()
        .fill(CARD_BG)
        .stroke(Stroke::new(1.0_f32, CARD_BORDER))
        .corner_radius(CornerRadius::same(8))
        .inner_margin(egui::Margin::symmetric(12, 10))
}

pub fn banner_aviso(ui: &mut egui::Ui, aviso: &mut Option<(String, bool)>) {
    let Some((msg, is_err)) = aviso.clone() else {
        return;
    };
    let (bg, border, text_col) = if is_err {
        (
            Color32::from_rgb(48, 24, 28),
            Color32::from_rgb(165, 65, 70),
            TEXT_ERR,
        )
    } else {
        (
            Color32::from_rgb(22, 44, 34),
            Color32::from_rgb(55, 135, 90),
            TEXT_OK,
        )
    };
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(6))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.colored_label(text_col, &msg);
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.small_button("Cerrar").clicked() {
                        *aviso = None;
                    }
                });
            });
        });
    ui.add_space(6.0);
}

pub fn kpi_card(
    ui: &mut egui::Ui,
    titulo: &str,
    valor: &str,
    valor_color: Color32,
    subtitulo: &str,
    extra: impl FnOnce(&mut egui::Ui),
) {
    card_frame().show(ui, |ui| {
        ui.set_min_height(78.0);
        ui.set_width(ui.available_width());
        ui.label(egui::RichText::new(titulo).small().color(TEXT_MUTED));
        ui.add_space(2.0);
        ui.label(
            egui::RichText::new(valor)
                .strong()
                .size(15.0)
                .color(valor_color),
        );
        if !subtitulo.is_empty() {
            ui.label(egui::RichText::new(subtitulo).small().color(TEXT_MUTED));
        }
        extra(ui);
    });
}

pub fn badge_pill(ui: &mut egui::Ui, texto: &str, color: Color32) {
    let bg = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 28);
    let border = Color32::from_rgba_unmultiplied(color.r(), color.g(), color.b(), 110);
    egui::Frame::new()
        .fill(bg)
        .stroke(Stroke::new(1.0_f32, border))
        .corner_radius(CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(7, 2))
        .show(ui, |ui| {
            ui.label(egui::RichText::new(texto).small().color(color));
        });
}

pub enum AccionPostResumen {
    Ninguna,
    AplicarCambios,
    VerBitacora(std::path::PathBuf),
}

pub fn render_progreso_o_resumen(
    ui: &mut egui::Ui,
    trabajando: bool,
    logs_en_vivo: &[String],
    resumen_opt: Option<&ResumenEjecucion>,
    filtro_movimientos: &mut String,
    guia_vacia: impl FnOnce(&mut egui::Ui),
) -> AccionPostResumen {
    if trabajando {
        card_frame().show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(egui::RichText::new("Ejecutando operación...").strong());
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .max_height(260.0)
                .show(ui, |ui| {
                    for linea in logs_en_vivo {
                        ui.monospace(linea);
                    }
                });
        });
        return AccionPostResumen::Ninguna;
    }

    let Some(res) = resumen_opt else {
        guia_vacia(ui);
        return AccionPostResumen::Ninguna;
    };

    if let Some(err) = &res.mensaje_error {
        egui::Frame::new()
            .fill(Color32::from_rgb(48, 24, 28))
            .stroke(Stroke::new(1.0_f32, Color32::from_rgb(165, 65, 70)))
            .corner_radius(CornerRadius::same(8))
            .inner_margin(egui::Margin::symmetric(12, 10))
            .show(ui, |ui| {
                ui.colored_label(TEXT_ERR, format!("Error: {}", err));
            });
        if res.cambios == 0 && res.bitacora.is_none() && res.movimientos.is_empty() {
            return AccionPostResumen::Ninguna;
        }
        ui.add_space(6.0);
    }

    let mut accion = AccionPostResumen::Ninguna;

    card_frame().show(ui, |ui| {
        ui.horizontal_wrapped(|ui| {
            let titulo = if res.simulacion {
                format!("VISTA PREVIA: {} cambios propuestos", res.cambios)
            } else {
                format!("COMPLETADO: {} cambios aplicados", res.cambios)
            };
            let col = if res.errores > 0 || res.simulacion {
                TEXT_WARN
            } else {
                TEXT_OK
            };
            ui.colored_label(col, egui::RichText::new(titulo).strong());
            ui.separator();
            ui.label(format!("Errores: {}", res.errores));
            ui.separator();
            ui.label(format!("Tiempo: {} s", res.segundos));

            if res.simulacion && res.cambios > 0 {
                ui.separator();
                let btn = egui::Button::new(
                    egui::RichText::new("Aplicar estos cambios ahora").color(Color32::WHITE),
                )
                .fill(ACCENT_GREEN);
                if ui.add(btn).clicked() {
                    accion = AccionPostResumen::AplicarCambios;
                }
            }

            if let Some(bp) = &res.bitacora {
                ui.separator();
                if ui.button("Ver bitácora generada").clicked() {
                    accion = AccionPostResumen::VerBitacora(bp.clone());
                }
            }
        });

        if !res.conteo.is_empty() {
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                for (k, v) in &res.conteo {
                    badge_pill(ui, &format!("{}: {}", k, v), color_accion(k));
                }
            });
        }
    });

    if !res.sin_clasificar.is_empty() {
        ui.add_space(6.0);
        ui.collapsing(
            format!(
                "Sin clasificar ({}) — permanecen en su lugar",
                res.sin_clasificar.len()
            ),
            |ui| {
                egui::ScrollArea::vertical()
                    .max_height(120.0)
                    .show(ui, |ui| {
                        for s in &res.sin_clasificar {
                            ui.monospace(format!("  • {}", s));
                        }
                    });
            },
        );
    }

    ui.add_space(8.0);
    ui.horizontal(|ui| {
        ui.label("Filtrar detalle:");
        ui.text_edit_singleline(filtro_movimientos);
        if !filtro_movimientos.is_empty() && ui.button("Limpiar").clicked() {
            filtro_movimientos.clear();
        }
    });
    ui.add_space(4.0);

    let q = filtro_movimientos.to_lowercase();
    let filtrados: Vec<&MovimientoPlaneado> = res
        .movimientos
        .iter()
        .filter(|m| {
            q.is_empty()
                || m.accion.to_lowercase().contains(&q)
                || m.origen.to_lowercase().contains(&q)
                || m.destino.to_lowercase().contains(&q)
                || m.nota.to_lowercase().contains(&q)
        })
        .collect();

    if filtrados.is_empty() {
        ui.label(egui::RichText::new("No hay movimientos para mostrar.").color(TEXT_MUTED));
        return accion;
    }

    let avail = ui.available_height().max(180.0);
    TableBuilder::new(ui)
        .striped(true)
        .resizable(true)
        .max_scroll_height(avail)
        .column(Column::initial(150.0).at_least(100.0))
        .column(Column::initial(250.0).at_least(120.0))
        .column(Column::initial(270.0).at_least(120.0))
        .column(Column::remainder().at_least(90.0))
        .header(24.0, |mut header| {
            header.col(|ui| {
                ui.strong("Acción");
            });
            header.col(|ui| {
                ui.strong("Origen");
            });
            header.col(|ui| {
                ui.strong("Destino");
            });
            header.col(|ui| {
                ui.strong("Nota");
            });
        })
        .body(|body| {
            body.rows(22.0, filtrados.len(), |mut row| {
                let m = filtrados[row.index()];
                row.col(|ui| {
                    badge_pill(ui, &m.accion, color_accion(&m.accion));
                });
                row.col(|ui| {
                    ui.label(&m.origen);
                });
                row.col(|ui| {
                    ui.label(&m.destino);
                });
                row.col(|ui| {
                    ui.label(egui::RichText::new(&m.nota).color(TEXT_MUTED));
                });
            });
        });

    accion
}
