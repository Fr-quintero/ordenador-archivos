use crate::core::bitacora::RegistroBitacora;
use crate::core::descargas::ModoDescargas;
use crate::core::documentos::ModoDocumentos;
use crate::ui::theme::{color_accion, TEXT_ERR, TEXT_MUTED, TEXT_WARN};
use crate::ui::widgets::{badge_pill, card_frame};
use crate::ui::{OrdenadorApp, OrigenBitacora, Pestana};
use eframe::egui;
use egui_extras::{Column, TableBuilder};

pub fn ui_bitacoras(app: &mut OrdenadorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Origen:");
        if ui
            .selectable_label(app.bit_origen == OrigenBitacora::Descargas, "Descargas")
            .clicked()
        {
            app.bit_origen = OrigenBitacora::Descargas;
            app.recargar_lista_bitacoras();
        }
        if ui
            .selectable_label(app.bit_origen == OrigenBitacora::Documentos, "Documentos")
            .clicked()
        {
            app.bit_origen = OrigenBitacora::Documentos;
            app.recargar_lista_bitacoras();
        }
        ui.separator();
        ui.label("Filtrar filas:");
        ui.text_edit_singleline(&mut app.bit_filtro);
        if !app.bit_filtro.is_empty() && ui.button("Limpiar").clicked() {
            app.bit_filtro.clear();
        }

        if let Some(sel) = &app.bit_seleccionada.clone() {
            let ya_rev = sel
                .file_name()
                .and_then(|s| s.to_str())
                .map(|n| n.ends_with("_REVERTIDA.csv"))
                .unwrap_or(true);
            if !ya_rev
                && ui
                    .add_enabled(!app.trabajando, egui::Button::new("Revertir esta bitácora"))
                    .clicked()
            {
                match app.bit_origen {
                    OrigenBitacora::Descargas => {
                        app.pestana = Pestana::Descargas;
                        app.iniciar_descargas(ModoDescargas::Revertir, Some(sel.clone()), false);
                    }
                    OrigenBitacora::Documentos => {
                        app.pestana = Pestana::Documentos;
                        app.iniciar_documentos(ModoDocumentos::Revertir, Some(sel.clone()), false);
                    }
                }
            }
        }
    });

    ui.add_space(8.0);
    ui.columns(2, |cols| {
        cols[0].set_max_width(300.0);
        card_frame().show(&mut cols[0], |ui| {
            ui.strong("Archivos CSV");
            ui.separator();
            if app.bit_lista.is_empty() {
                ui.label(
                    egui::RichText::new("Todavía no hay bitácoras en esta carpeta.")
                        .color(TEXT_MUTED),
                );
            } else {
                egui::ScrollArea::vertical().show(ui, |ui| {
                    let lista = app.bit_lista.clone();
                    for b in lista {
                        let selected = app.bit_seleccionada.as_ref() == Some(&b.path);
                        ui.horizontal(|ui| {
                            if ui.selectable_label(selected, &b.nombre).clicked() {
                                app.cargar_bitacora(b.path);
                            }
                            if b.revertida {
                                badge_pill(ui, "revertida", TEXT_WARN);
                            }
                        });
                    }
                });
            }
        });

        if let Some(err) = &app.bit_error {
            cols[1].colored_label(TEXT_ERR, err);
        } else {
            let q = app.bit_filtro.to_lowercase();
            let filas: Vec<&RegistroBitacora> = app
                .bit_filas
                .iter()
                .filter(|r| {
                    q.is_empty()
                        || r.accion.to_lowercase().contains(&q)
                        || r.origen.to_lowercase().contains(&q)
                        || r.destino.to_lowercase().contains(&q)
                        || r.nota.to_lowercase().contains(&q)
                })
                .collect();

            cols[1].label(
                egui::RichText::new(format!("Registros mostrados: {}", filas.len()))
                    .small()
                    .color(TEXT_MUTED),
            );
            cols[1].add_space(4.0);
            let avail = cols[1].available_height().max(220.0);
            TableBuilder::new(&mut cols[1])
                .striped(true)
                .resizable(true)
                .max_scroll_height(avail)
                .column(Column::initial(135.0).at_least(90.0))
                .column(Column::initial(200.0).at_least(100.0))
                .column(Column::initial(220.0).at_least(100.0))
                .column(Column::remainder().at_least(80.0))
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
                    body.rows(22.0, filas.len(), |mut row| {
                        let r = filas[row.index()];
                        row.col(|ui| {
                            badge_pill(ui, &r.accion, color_accion(&r.accion));
                        });
                        row.col(|ui| {
                            ui.label(&r.origen);
                        });
                        row.col(|ui| {
                            ui.label(&r.destino);
                        });
                        row.col(|ui| {
                            ui.label(egui::RichText::new(&r.nota).color(TEXT_MUTED));
                        });
                    });
                });
        }
    });
}
