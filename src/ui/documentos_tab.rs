use crate::core::documentos::ModoDocumentos;
use crate::sys;
use crate::ui::theme::{ACCENT_GREEN, TEXT_INFO, TEXT_MUTED, TEXT_OK, TEXT_WARN};
use crate::ui::widgets::{
    card_frame, kpi_card, plural, render_progreso_o_resumen, AccionPostResumen,
};
use crate::ui::{OrdenadorApp, OrigenBitacora, Pestana};
use eframe::egui::{self, Color32};

pub fn ui_documentos(app: &mut OrdenadorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Carpeta objetivo:");
        ui.monospace(app.ruta_documentos.display().to_string());
        if ui
            .add_enabled(!app.trabajando, egui::Button::new("Cambiar..."))
            .clicked()
        {
            if let Some(dir) = rfd::FileDialog::new()
                .set_directory(&app.ruta_documentos)
                .pick_folder()
            {
                app.ruta_documentos = dir;
                app.ultimo_resumen_docs = None;
                app.refrescar_estados();
            }
        }
        if ui
            .add_enabled(!app.trabajando, egui::Button::new("Restablecer"))
            .clicked()
        {
            app.ruta_documentos = sys::carpeta_documentos();
            app.ultimo_resumen_docs = None;
            app.refrescar_estados();
        }
        if ui.button("Abrir carpeta").clicked() {
            let _ = sys::abrir_en_explorador(&app.ruta_documentos);
        }
    });

    ui.add_space(8.0);
    ui.columns(3, |cols| {
        let pend = app.est_documentos.pendientes_clasificar;
        kpi_card(
            &mut cols[0],
            "Clasificables",
            &plural(pend, "elemento", "elementos"),
            if pend > 0 { TEXT_WARN } else { TEXT_OK },
            if pend == 0 {
                "Todo clasificado"
            } else {
                "Listos para organizar"
            },
            |_| {},
        );

        let sin_r = app.est_documentos.sin_clasificar;
        kpi_card(
            &mut cols[1],
            "Sin regla",
            &plural(sin_r, "elemento", "elementos"),
            TEXT_MUTED,
            "Permanecen en su lugar",
            |_| {},
        );

        let (val_r, col_r, sub_r) = if let Some(rev) = &app.est_documentos.ultima_revertible {
            let nombre = rev
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("bitácora");
            ("Disponible".to_string(), TEXT_OK, nombre.to_string())
        } else {
            (
                "Ninguna".to_string(),
                TEXT_MUTED,
                "Sin bitácoras pendientes".to_string(),
            )
        };
        kpi_card(
            &mut cols[2],
            "Última revertible",
            &val_r,
            col_r,
            &sub_r,
            |_| {},
        );
    });

    ui.add_space(10.0);
    let bloqueo_cfg = app.config_error.is_some();
    ui.horizontal(|ui| {
        if ui
            .add_enabled(
                !app.trabajando && !bloqueo_cfg,
                egui::Button::new("Vista previa (Simular)"),
            )
            .clicked()
        {
            app.iniciar_documentos(ModoDocumentos::Simular, None, false);
        }

        let btn_ord = egui::Button::new(
            egui::RichText::new("Ordenar Documentos ahora").color(Color32::WHITE),
        )
        .fill(ACCENT_GREEN);
        if ui
            .add_enabled(!app.trabajando && !bloqueo_cfg, btn_ord)
            .clicked()
        {
            app.iniciar_documentos(ModoDocumentos::Ordenar, None, false);
        }

        let puede_revertir =
            !app.trabajando && !bloqueo_cfg && app.est_documentos.ultima_revertible.is_some();
        if ui
            .add_enabled(puede_revertir, egui::Button::new("Deshacer última"))
            .clicked()
        {
            app.iniciar_documentos(ModoDocumentos::Revertir, None, false);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if let Some(ult) = app.est_documentos.ultima_bitacora.clone() {
                if ui.button("Ver última bitácora").clicked() {
                    app.bit_origen = OrigenBitacora::Documentos;
                    app.pestana = Pestana::Bitacoras;
                    app.recargar_lista_bitacoras();
                    app.cargar_bitacora(ult);
                }
            }
        });
    });

    ui.add_space(10.0);
    let resumen = app.ultimo_resumen_docs.clone();
    let trabajando = app.trabajando;
    let logs = app.logs_en_vivo.clone();
    let config_docs = app.config.documentos.clone();
    let accion = render_progreso_o_resumen(
        ui,
        trabajando,
        &logs,
        resumen.as_ref(),
        &mut app.filtro_movimientos,
        |ui| {
            ui.columns(2, |cols| {
                card_frame().show(&mut cols[0], |ui| {
                    ui.label(
                        egui::RichText::new("Carpetas protegidas (no se tocan)")
                            .strong()
                            .color(TEXT_INFO),
                    );
                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new(
                            "Además se protegen reparse points y carpetas con prefijo '_' o '00 - '.",
                        )
                        .small()
                        .color(TEXT_MUTED),
                    );
                    ui.add_space(6.0);
                    egui::ScrollArea::vertical()
                        .id_salt("scroll_no_tocar")
                        .max_height(210.0)
                        .show(ui, |ui| {
                            for p in &config_docs.no_tocar {
                                ui.monospace(format!("• {}", p));
                            }
                        });
                });

                card_frame().show(&mut cols[1], |ui| {
                    ui.label(
                        egui::RichText::new("Categorías activas (config.json)")
                            .strong()
                            .color(TEXT_INFO),
                    );
                    ui.add_space(6.0);
                    let mut cats: Vec<(&String, &String)> = config_docs.categorias.iter().collect();
                    cats.sort_by(|a, b| a.1.cmp(b.1));
                    egui::ScrollArea::vertical()
                        .id_salt("scroll_cats_docs")
                        .max_height(230.0)
                        .show(ui, |ui| {
                            for (cod, carpeta) in cats {
                                ui.horizontal(|ui| {
                                    ui.monospace(format!("[{}]", cod));
                                    ui.label(carpeta);
                                });
                            }
                        });
                });
            });
        },
    );

    if let Some(res_ref) = &resumen {
        if let Some(err) = &res_ref.mensaje_error {
            if err.contains("Bitácora antigua sin hash") {
                ui.add_space(6.0);
                if ui
                    .button("Confirmar reversión de bitácora antigua (sin hash)")
                    .clicked()
                {
                    let bit = res_ref.bitacora.clone();
                    app.iniciar_documentos(ModoDocumentos::Revertir, bit, true);
                }
            }
        }
    }

    match accion {
        AccionPostResumen::Ninguna => {}
        AccionPostResumen::AplicarCambios => {
            app.iniciar_documentos(ModoDocumentos::Ordenar, None, false);
        }
        AccionPostResumen::VerBitacora(bp) => {
            app.bit_origen = OrigenBitacora::Documentos;
            app.pestana = Pestana::Bitacoras;
            app.recargar_lista_bitacoras();
            app.cargar_bitacora(bp);
        }
    }
}
