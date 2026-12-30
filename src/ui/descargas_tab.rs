use crate::core::descargas::{detener_vigilancia, vigilancia_activa, ModoDescargas};
use crate::sys;
use crate::ui::theme::{ACCENT_BLUE, ACCENT_GREEN, TEXT_INFO, TEXT_MUTED, TEXT_OK, TEXT_WARN};
use crate::ui::widgets::{
    card_frame, formatear_fecha_corta, kpi_card, plural, render_progreso_o_resumen,
    AccionPostResumen,
};
use crate::ui::{OrdenadorApp, OrigenBitacora, Pestana, NOMBRE_TAREA, NOMBRE_TAREA_VIGILANCIA};
use eframe::egui::{self, Color32};

pub fn ui_descargas(app: &mut OrdenadorApp, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.label("Carpeta objetivo:");
        ui.monospace(app.ruta_descargas.display().to_string());
        if ui
            .add_enabled(!app.trabajando, egui::Button::new("Cambiar..."))
            .clicked()
        {
            if let Some(dir) = rfd::FileDialog::new()
                .set_directory(&app.ruta_descargas)
                .pick_folder()
            {
                app.ruta_descargas = dir;
                app.ultimo_resumen_desc = None;
                app.refrescar_estados();
            }
        }
        if ui
            .add_enabled(!app.trabajando, egui::Button::new("Restablecer"))
            .clicked()
        {
            app.ruta_descargas = sys::carpeta_descargas();
            app.ultimo_resumen_desc = None;
            app.refrescar_estados();
        }
        if ui.button("Abrir carpeta").clicked() {
            let _ = sys::abrir_en_explorador(&app.ruta_descargas);
        }
    });

    ui.add_space(8.0);
    ui.columns(4, |cols| {
        // KPI 1: Pendientes
        let total_pend = app.est_descargas.archivos_sueltos + app.est_descargas.carpetas_sueltas;
        let (val_p, col_p, sub_p) = if total_pend == 0 {
            (
                "En orden".to_string(),
                TEXT_OK,
                "Sin elementos sueltos".to_string(),
            )
        } else {
            (
                plural(app.est_descargas.archivos_sueltos, "archivo", "archivos"),
                TEXT_WARN,
                plural(
                    app.est_descargas.carpetas_sueltas,
                    "carpeta suelta",
                    "carpetas sueltas",
                ),
            )
        };
        kpi_card(&mut cols[0], "Pendientes en raíz", &val_p, col_p, &sub_p, |_| {});

        // KPI 2: Última limpieza
        let (val_u, sub_u) = if let Some(f) = &app.est_descargas.ultima_limpieza {
            let orig = app
                .est_descargas
                .ultimo_origen
                .as_deref()
                .unwrap_or("manual");
            (formatear_fecha_corta(f), format!("Origen: {}", orig))
        } else {
            ("Sin registro".to_string(), "Aún sin corridas".to_string())
        };
        kpi_card(&mut cols[1], "Última limpieza", &val_u, Color32::WHITE, &sub_u, |_| {});

        // KPI 3: Orden al descargar (vigilancia)
        let (val_v, col_v, sub_v) = if app.vigilancia_activa {
            (
                "Activo".to_string(),
                TEXT_OK,
                if app.info_tarea_vigilancia.existe && app.info_tarea_vigilancia.activa {
                    "En vivo + inicio Windows".to_string()
                } else {
                    "En vivo".to_string()
                },
            )
        } else {
            ("Inactivo".to_string(), TEXT_MUTED, "Modo manual".to_string())
        };
        let ruta_desc = app.ruta_descargas.clone();
        let vig_activa = app.vigilancia_activa;
        let ocupado = app.trabajando || app.refrescando;
        kpi_card(&mut cols[2], "Orden al descargar", &val_v, col_v, &sub_v, |ui| {
            ui.add_space(4.0);
            let btn = if vig_activa {
                egui::Button::new("Detener")
            } else {
                egui::Button::new(egui::RichText::new("Activar").color(Color32::WHITE))
                    .fill(ACCENT_BLUE)
            };
            if ui.add_enabled(!ocupado, btn).clicked() {
                if let Ok(exe) = std::env::current_exe() {
                    app.ejecutar_accion_aux(move || {
                        if vig_activa {
                            detener_vigilancia(&ruta_desc);
                            for _ in 0..20 {
                                if !vigilancia_activa(&ruta_desc) {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(100));
                            }
                            match sys::deshabilitar_tarea(NOMBRE_TAREA_VIGILANCIA) {
                                Ok(()) => (
                                    "Orden automático al descargar detenido.".into(),
                                    false,
                                    true,
                                ),
                                Err(e) => (
                                    format!("Vigilancia detenida, pero falló al deshabilitar tarea: {}", e),
                                    true,
                                    true,
                                ),
                            }
                        } else {
                            if let Err(e) =
                                sys::registrar_tarea_vigilancia(NOMBRE_TAREA_VIGILANCIA, &exe, &ruta_desc)
                            {
                                return (e, true, true);
                            }
                            if let Err(e) = sys::lanzar_vigilante_background(&exe, &ruta_desc) {
                                return (e, true, true);
                            }
                            for _ in 0..20 {
                                if vigilancia_activa(&ruta_desc) {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(100));
                            }
                            (
                                "Orden automático al descargar activado (en vivo + inicio Windows).".into(),
                                false,
                                true,
                            )
                        }
                    });
                }
            }
        });

        // KPI 4: Tarea semanal lunes 09:00
        let (val_t, col_t, sub_t, lbl_t) = if !app.info_tarea.existe {
            (
                "No instalada".to_string(),
                TEXT_MUTED,
                "Lunes 09:00".to_string(),
                "Activar lunes 09:00",
            )
        } else if app.info_tarea.activa {
            (
                "Activa".to_string(),
                TEXT_OK,
                app.info_tarea
                    .proxima
                    .as_ref()
                    .map(|p| format!("Próx: {}", p))
                    .unwrap_or_else(|| "Lunes 09:00".to_string()),
                "Pausar",
            )
        } else {
            (
                "Pausada".to_string(),
                TEXT_WARN,
                "Lunes 09:00".to_string(),
                "Reactivar",
            )
        };
        kpi_card(&mut cols[3], "Tarea semanal", &val_t, col_t, &sub_t, |ui| {
            ui.add_space(4.0);
            if ui.add_enabled(!ocupado, egui::Button::new(lbl_t)).clicked() {
                if let Ok(exe) = std::env::current_exe() {
                    app.ejecutar_accion_aux(move || match sys::alternar_tarea_programada(NOMBRE_TAREA, &exe) {
                        Ok(act) => (
                            if act {
                                "Tarea programada activada (lunes 09:00).".into()
                            } else {
                                "Tarea programada pausada.".into()
                            },
                            false,
                            true,
                        ),
                        Err(e) => (e, true, false),
                    });
                }
            }
        });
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
            app.iniciar_descargas(ModoDescargas::Simular, None, false);
        }

        let btn_ord = egui::Button::new(
            egui::RichText::new("Ordenar todo").color(Color32::WHITE),
        )
        .fill(ACCENT_GREEN);
        if ui
            .add_enabled(!app.trabajando && !bloqueo_cfg, btn_ord)
            .clicked()
        {
            app.iniciar_descargas(ModoDescargas::Ordenar, None, false);
        }

        if ui
            .add_enabled(
                !app.trabajando && !bloqueo_cfg,
                egui::Button::new("Solo raíz"),
            )
            .clicked()
        {
            app.iniciar_descargas(ModoDescargas::SoloRaiz, None, false);
        }

        let puede_rev =
            !app.trabajando && !bloqueo_cfg && app.est_descargas.ultima_revertible.is_some();
        if ui
            .add_enabled(puede_rev, egui::Button::new("Deshacer última"))
            .clicked()
        {
            app.iniciar_descargas(ModoDescargas::Revertir, None, false);
        }

        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if ui
                .add_enabled(
                    !app.trabajando && !app.refrescando,
                    egui::Button::new("Acceso directo Escritorio"),
                )
                .clicked()
            {
                if let Ok(exe) = std::env::current_exe() {
                    app.ejecutar_accion_aux(move || {
                        match sys::crear_acceso_directo_escritorio(&exe, "Ordenador de Archivos") {
                            Ok(p) => (
                                format!("Acceso directo creado: {}", p.display()),
                                false,
                                false,
                            ),
                            Err(e) => (e, true, false),
                        }
                    });
                }
            }
            if let Some(ult) = app.est_descargas.ultima_bitacora.clone() {
                if ui.button("Ver última bitácora").clicked() {
                    app.bit_origen = OrigenBitacora::Descargas;
                    app.pestana = Pestana::Bitacoras;
                    app.recargar_lista_bitacoras();
                    app.cargar_bitacora(ult);
                }
            }
        });
    });

    ui.add_space(10.0);
    let resumen = app.ultimo_resumen_desc.clone();
    let trabajando = app.trabajando;
    let logs = app.logs_en_vivo.clone();
    let accion = render_progreso_o_resumen(
        ui,
        trabajando,
        &logs,
        resumen.as_ref(),
        &mut app.filtro_movimientos,
        |ui| {
            card_frame().show(ui, |ui| {
                ui.label(
                    egui::RichText::new("Cómo organiza Descargas")
                        .strong()
                        .color(TEXT_INFO),
                );
                ui.add_space(4.0);
                ui.label(
                    egui::RichText::new(
                        "Pulsa 'Vista previa (Simular)' para ver el detalle exacto antes de mover nada.",
                    )
                    .color(TEXT_MUTED),
                );
                ui.add_space(8.0);
                let items = [
                    ("01_Documentos", "PDF, Office, texto y carpetas temáticas ordenadas por tipo."),
                    ("02_Instaladores_Software", "Ejecutables (.exe, .msi) e imágenes ISO."),
                    ("03_Comprimidos", "Archivos .zip, .rar, .7z, .tar, .gz."),
                    ("04_Multimedia", "Imágenes, audio y video prefijados con fecha (YYYYMMDD)."),
                    ("05_Codigo_Proyectos", "Scripts, SQL, JSON, YAML y código fuente."),
                    ("_Duplicados_exactos / _Para_Revisar", "Copias idénticas por MD5 y archivos de 0 bytes."),
                ];
                for (carpeta, desc) in items {
                    ui.horizontal(|ui| {
                        ui.monospace(carpeta);
                        ui.label(egui::RichText::new(format!("— {}", desc)).color(TEXT_MUTED));
                    });
                }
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
                    app.iniciar_descargas(ModoDescargas::Revertir, bit, true);
                }
            }
        }
    }

    match accion {
        AccionPostResumen::Ninguna => {}
        AccionPostResumen::AplicarCambios => {
            app.iniciar_descargas(ModoDescargas::Ordenar, None, false)
        }
        AccionPostResumen::VerBitacora(bp) => {
            app.bit_origen = OrigenBitacora::Descargas;
            app.pestana = Pestana::Bitacoras;
            app.recargar_lista_bitacoras();
            app.cargar_bitacora(bp);
        }
    }
}
