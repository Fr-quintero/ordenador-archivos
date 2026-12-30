use crate::core::bitacora::{leer_bitacora, listar_bitacoras, ArchivoBitacora, RegistroBitacora};
use crate::core::common::{MovimientoPlaneado, ResumenEjecucion};
use crate::core::config::{
    cargar_config_o_default, config_path_default, guardar_config, AppConfig,
};
use crate::core::descargas::{
    detener_vigilancia, ejecutar_descargas, obtener_estado_descargas, vigilancia_activa,
    EstadoDescargas, ModoDescargas, OpcionesDescargas, REP_DIR,
};
use crate::core::documentos::{
    dir_bitacoras, ejecutar_documentos, obtener_estado_documentos_con_config, EstadoDocumentos,
    ModoDocumentos, OpcionesDocumentos,
};
use crate::core::drive;
use crate::sys::{self, InfoTarea};
use eframe::egui;
use egui_extras::{Column, TableBuilder};
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;

const NOMBRE_TAREA: &str = "Ordenar Descargas";
const NOMBRE_TAREA_VIGILANCIA: &str = "Vigilar Descargas";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Pestana {
    Descargas,
    Documentos,
    Bitacoras,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum OrigenBitacora {
    Descargas,
    Documentos,
}

enum MensajeTrabajo {
    Log(String),
    Terminado {
        objetivo: Pestana,
        resumen: ResumenEjecucion,
    },
}

enum MensajeAux {
    Estados {
        est_descargas: Box<EstadoDescargas>,
        est_documentos: Box<EstadoDocumentos>,
        drive_abierto: bool,
        info_tarea: InfoTarea,
        info_tarea_vigilancia: InfoTarea,
        vigilancia_activa: bool,
    },
    Aviso {
        mensaje: String,
        es_error: bool,
        refrescar: bool,
    },
}

pub struct OrdenadorApp {
    pestana: Pestana,
    ruta_descargas: PathBuf,
    ruta_documentos: PathBuf,
    estado_json_descargas: PathBuf,
    config_path: PathBuf,
    config: AppConfig,
    sin_drive: bool,

    drive_abierto: bool,
    info_tarea: InfoTarea,
    info_tarea_vigilancia: InfoTarea,
    vigilancia_activa: bool,
    est_descargas: EstadoDescargas,
    est_documentos: EstadoDocumentos,

    trabajando: bool,
    refrescando: bool,
    logs_en_vivo: Vec<String>,
    rx_trabajo: Option<Receiver<MensajeTrabajo>>,
    rx_aux: Option<Receiver<MensajeAux>>,

    ultimo_resumen_desc: Option<ResumenEjecucion>,
    ultimo_resumen_docs: Option<ResumenEjecucion>,
    filtro_movimientos: String,
    aviso_ui: Option<(String, bool)>, // (mensaje, es_error)

    // Visor de bitacoras
    bit_origen: OrigenBitacora,
    bit_lista: Vec<ArchivoBitacora>,
    bit_seleccionada: Option<PathBuf>,
    bit_filas: Vec<RegistroBitacora>,
    bit_filtro: String,
    bit_error: Option<String>,
}

impl OrdenadorApp {
    pub fn new(_cc: &eframe::CreationContext<'_>) -> Self {
        let ruta_descargas = sys::carpeta_descargas();
        let ruta_documentos = sys::carpeta_documentos();
        let estado_json_descargas = estado_json_default();
        let config_path = config_path_default();
        let config = cargar_config_o_default(Some(&config_path));

        let mut app = Self {
            pestana: Pestana::Descargas,
            ruta_descargas,
            ruta_documentos,
            estado_json_descargas,
            config_path,
            config,
            sin_drive: false,
            drive_abierto: false,
            info_tarea: InfoTarea {
                existe: false,
                activa: false,
                proxima: None,
            },
            info_tarea_vigilancia: InfoTarea {
                existe: false,
                activa: false,
                proxima: None,
            },
            vigilancia_activa: false,
            est_descargas: EstadoDescargas {
                archivos_sueltos: 0,
                carpetas_sueltas: 0,
                ultima_limpieza: None,
                ultimo_origen: None,
                ultima_bitacora: None,
                ultima_revertible: None,
            },
            est_documentos: EstadoDocumentos {
                pendientes_clasificar: 0,
                sin_clasificar: 0,
                ultima_bitacora: None,
                ultima_revertible: None,
            },
            trabajando: false,
            refrescando: false,
            logs_en_vivo: Vec::new(),
            rx_trabajo: None,
            rx_aux: None,
            ultimo_resumen_desc: None,
            ultimo_resumen_docs: None,
            filtro_movimientos: String::new(),
            aviso_ui: None,
            bit_origen: OrigenBitacora::Descargas,
            bit_lista: Vec::new(),
            bit_seleccionada: None,
            bit_filas: Vec::new(),
            bit_filtro: String::new(),
            bit_error: None,
        };
        app.recargar_lista_bitacoras();
        app.refrescar_estados();
        app
    }

    fn refrescar_estados(&mut self) {
        if self.refrescando {
            return;
        }
        self.config = cargar_config_o_default(Some(&self.config_path));
        self.refrescando = true;
        let ruta_desc = self.ruta_descargas.clone();
        let ruta_docs = self.ruta_documentos.clone();
        let estado_json = self.estado_json_descargas.clone();
        let cfg_docs = self.config.documentos.clone();
        let (tx, rx) = mpsc::channel();
        self.rx_aux = Some(rx);

        thread::spawn(move || {
            let est_descargas = obtener_estado_descargas(&ruta_desc, Some(&estado_json));
            let est_documentos = obtener_estado_documentos_con_config(&ruta_docs, &cfg_docs);
            let drive_abierto = drive::esta_abierto();
            let info_tarea = sys::consultar_tarea_programada(NOMBRE_TAREA);
            let info_tarea_vigilancia = sys::consultar_tarea_programada(NOMBRE_TAREA_VIGILANCIA);
            let vigilancia_activa = vigilancia_activa(&ruta_desc);
            let _ = tx.send(MensajeAux::Estados {
                est_descargas: Box::new(est_descargas),
                est_documentos: Box::new(est_documentos),
                drive_abierto,
                info_tarea,
                info_tarea_vigilancia,
                vigilancia_activa,
            });
        });
    }

    fn ejecutar_accion_aux(&mut self, f: impl FnOnce() -> (String, bool, bool) + Send + 'static) {
        if self.refrescando {
            return;
        }
        self.refrescando = true;
        let (tx, rx) = mpsc::channel();
        self.rx_aux = Some(rx);
        thread::spawn(move || {
            let (mensaje, es_error, refrescar) = f();
            let _ = tx.send(MensajeAux::Aviso {
                mensaje,
                es_error,
                refrescar,
            });
        });
    }

    fn recargar_lista_bitacoras(&mut self) {
        let dir = match self.bit_origen {
            OrigenBitacora::Descargas => self.ruta_descargas.join(REP_DIR),
            OrigenBitacora::Documentos => dir_bitacoras(&self.ruta_documentos),
        };
        self.bit_lista = listar_bitacoras(&dir);
        if let Some(primera) = self.bit_lista.first() {
            let p = primera.path.clone();
            self.cargar_bitacora(p);
        } else {
            self.bit_seleccionada = None;
            self.bit_filas.clear();
            self.bit_error = None;
        }
    }

    fn cargar_bitacora(&mut self, path: PathBuf) {
        self.bit_seleccionada = Some(path.clone());
        match leer_bitacora(&path) {
            Ok(rows) => {
                self.bit_filas = rows;
                self.bit_error = None;
            }
            Err(e) => {
                self.bit_filas.clear();
                self.bit_error = Some(e);
            }
        }
    }

    fn iniciar_descargas(&mut self, modo: ModoDescargas, bitacora: Option<PathBuf>) {
        if self.trabajando {
            return;
        }
        self.trabajando = true;
        self.logs_en_vivo.clear();
        self.aviso_ui = None;
        self.filtro_movimientos.clear();
        let (tx, rx) = mpsc::channel();
        self.rx_trabajo = Some(rx);

        let opts = OpcionesDescargas {
            root: self.ruta_descargas.clone(),
            modo,
            sin_drive: self.sin_drive,
            origen_corrida: "manual".into(),
            estado_path: Some(self.estado_json_descargas.clone()),
            bitacora_a_revertir: bitacora,
            config: Some(self.config.descargas.clone()),
        };

        thread::spawn(move || {
            let res = ejecutar_descargas(&opts, &|msg| {
                let _ = tx.send(MensajeTrabajo::Log(msg.to_string()));
            });
            let _ = tx.send(MensajeTrabajo::Terminado {
                objetivo: Pestana::Descargas,
                resumen: res,
            });
        });
    }

    fn iniciar_documentos(&mut self, modo: ModoDocumentos, bitacora: Option<PathBuf>) {
        if self.trabajando {
            return;
        }
        self.trabajando = true;
        self.logs_en_vivo.clear();
        self.aviso_ui = None;
        self.filtro_movimientos.clear();
        let (tx, rx) = mpsc::channel();
        self.rx_trabajo = Some(rx);

        let opts = OpcionesDocumentos {
            root: self.ruta_documentos.clone(),
            modo,
            sin_drive: self.sin_drive,
            bitacora_a_revertir: bitacora,
            config: Some(self.config.documentos.clone()),
        };

        thread::spawn(move || {
            let res = ejecutar_documentos(&opts, &|msg| {
                let _ = tx.send(MensajeTrabajo::Log(msg.to_string()));
            });
            let _ = tx.send(MensajeTrabajo::Terminado {
                objetivo: Pestana::Documentos,
                resumen: res,
            });
        });
    }

    fn procesar_mensajes(&mut self, ctx: &egui::Context) {
        let mut terminado = None;
        if let Some(rx) = &self.rx_trabajo {
            while let Ok(msg) = rx.try_recv() {
                match msg {
                    MensajeTrabajo::Log(l) => self.logs_en_vivo.push(l),
                    MensajeTrabajo::Terminado { objetivo, resumen } => {
                        terminado = Some((objetivo, resumen));
                    }
                }
            }
        }
        if let Some((objetivo, resumen)) = terminado {
            self.trabajando = false;
            self.rx_trabajo = None;
            match objetivo {
                Pestana::Descargas => self.ultimo_resumen_desc = Some(resumen),
                Pestana::Documentos => self.ultimo_resumen_docs = Some(resumen),
                Pestana::Bitacoras => {}
            }
            self.refrescar_estados();
            self.recargar_lista_bitacoras();
        }

        let mut aux_msgs = Vec::new();
        if let Some(rx) = &self.rx_aux {
            while let Ok(msg) = rx.try_recv() {
                aux_msgs.push(msg);
            }
        }
        for msg in aux_msgs {
            self.refrescando = false;
            self.rx_aux = None;
            match msg {
                MensajeAux::Estados {
                    est_descargas,
                    est_documentos,
                    drive_abierto,
                    info_tarea,
                    info_tarea_vigilancia,
                    vigilancia_activa,
                } => {
                    self.est_descargas = *est_descargas;
                    self.est_documentos = *est_documentos;
                    self.drive_abierto = drive_abierto;
                    self.info_tarea = info_tarea;
                    self.info_tarea_vigilancia = info_tarea_vigilancia;
                    self.vigilancia_activa = vigilancia_activa;
                }
                MensajeAux::Aviso {
                    mensaje,
                    es_error,
                    refrescar,
                } => {
                    self.aviso_ui = Some((mensaje, es_error));
                    if refrescar {
                        self.refrescar_estados();
                    }
                }
            }
        }

        if self.trabajando || self.refrescando {
            ctx.request_repaint_after(std::time::Duration::from_millis(80));
        }
    }
}

pub fn estado_json_default() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    local.join("OrdenadorArchivos").join("estado.json")
}

impl eframe::App for OrdenadorApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.procesar_mensajes(ctx);

        egui::TopBottomPanel::top("barra_superior").show(ctx, |ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.heading("Ordenador de Archivos");
                ui.separator();

                ui.selectable_value(&mut self.pestana, Pestana::Descargas, "Descargas");
                ui.selectable_value(&mut self.pestana, Pestana::Documentos, "Documentos");
                if ui
                    .selectable_label(self.pestana == Pestana::Bitacoras, "Bitácoras")
                    .clicked()
                {
                    self.pestana = Pestana::Bitacoras;
                    self.recargar_lista_bitacoras();
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let lbl_act = if self.refrescando {
                        "Actualizando..."
                    } else {
                        "Actualizar"
                    };
                    if ui
                        .add_enabled(!self.trabajando && !self.refrescando, egui::Button::new(lbl_act))
                        .clicked()
                    {
                        self.refrescar_estados();
                    }
                    if ui
                        .add_enabled(!self.trabajando, egui::Button::new("Config.json"))
                        .clicked()
                    {
                        if !sys::ruta_larga(&self.config_path).exists() {
                            if let Err(e) = guardar_config(&self.config_path, &self.config) {
                                self.aviso_ui = Some((e, true));
                            }
                        }
                        if sys::ruta_larga(&self.config_path).exists() {
                            let _ = sys::abrir_en_explorador(&self.config_path);
                            self.aviso_ui = Some((
                                "Editando config.json. Pulsa 'Actualizar' al guardar para recargar reglas.".into(),
                                false,
                            ));
                        }
                    }
                    ui.checkbox(&mut self.sin_drive, "Omitir Google Drive");
                    let (drive_txt, drive_col) = if self.drive_abierto {
                        ("Drive: abierto", egui::Color32::from_rgb(240, 190, 80))
                    } else {
                        ("Drive: cerrado", egui::Color32::from_rgb(130, 200, 140))
                    };
                    ui.colored_label(drive_col, drive_txt);
                });
            });
            ui.add_space(6.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            if let Some((msg, is_err)) = &self.aviso_ui.clone() {
                let col = if *is_err {
                    egui::Color32::from_rgb(235, 100, 100)
                } else {
                    egui::Color32::from_rgb(110, 210, 130)
                };
                ui.horizontal(|ui| {
                    ui.colored_label(col, msg);
                    if ui.small_button("Cerrar").clicked() {
                        self.aviso_ui = None;
                    }
                });
                ui.separator();
            }

            match self.pestana {
                Pestana::Descargas => self.ui_descargas(ui),
                Pestana::Documentos => self.ui_documentos(ui),
                Pestana::Bitacoras => self.ui_bitacoras(ui),
            }
        });
    }
}

impl OrdenadorApp {
    fn ui_descargas(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Carpeta objetivo:");
            ui.monospace(self.ruta_descargas.display().to_string());
            if ui.add_enabled(!self.trabajando, egui::Button::new("Cambiar...")).clicked() {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_directory(&self.ruta_descargas)
                    .pick_folder()
                {
                    self.ruta_descargas = dir;
                    self.ultimo_resumen_desc = None;
                    self.refrescar_estados();
                }
            }
            if ui.add_enabled(!self.trabajando, egui::Button::new("Restablecer")).clicked() {
                self.ruta_descargas = sys::carpeta_descargas();
                self.ultimo_resumen_desc = None;
                self.refrescar_estados();
            }
            if ui.button("Abrir carpeta").clicked() {
                let _ = sys::abrir_en_explorador(&self.ruta_descargas);
            }
        });

        ui.add_space(8.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let pend_txt = if self.est_descargas.archivos_sueltos + self.est_descargas.carpetas_sueltas == 0 {
                    "Todo ordenado en raíz".to_string()
                } else {
                    format!(
                        "{} archivos · {} carpetas sueltas",
                        self.est_descargas.archivos_sueltos, self.est_descargas.carpetas_sueltas
                    )
                };
                ui.label(egui::RichText::new("Estado: ").strong());
                ui.label(pend_txt);
                ui.separator();

                if let Some(f) = &self.est_descargas.ultima_limpieza {
                    let orig = self
                        .est_descargas
                        .ultimo_origen
                        .as_deref()
                        .unwrap_or("manual");
                    ui.label(format!("Última limpieza: {} ({})", f, orig));
                } else {
                    ui.label("Última limpieza: ninguna registrada");
                }
                ui.separator();

                let tarea_txt = if !self.info_tarea.existe {
                    "Automática lunes 09:00: No instalada".to_string()
                } else if self.info_tarea.activa {
                    format!(
                        "Automática lunes 09:00: Activa{}",
                        self.info_tarea
                            .proxima
                            .as_ref()
                            .map(|p| format!(" (próx. {})", p))
                            .unwrap_or_default()
                    )
                } else {
                    "Automática lunes 09:00: Pausada".to_string()
                };
                ui.label(tarea_txt);
                ui.separator();

                let (vig_txt, vig_col) = if self.vigilancia_activa {
                    (
                        if self.info_tarea_vigilancia.existe && self.info_tarea_vigilancia.activa {
                            "Al descargar: Activo (en vivo + inicio Windows)"
                        } else {
                            "Al descargar: Activo (en vivo)"
                        },
                        egui::Color32::from_rgb(110, 215, 130),
                    )
                } else {
                    ("Al descargar: Inactivo", egui::Color32::GRAY)
                };
                ui.colored_label(vig_col, vig_txt);
            });
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            let btn_sim = egui::Button::new("Vista previa (Simular)");
            if ui.add_enabled(!self.trabajando, btn_sim).clicked() {
                self.iniciar_descargas(ModoDescargas::Simular, None);
            }

            let btn_ord = egui::Button::new(
                egui::RichText::new("Ordenar todo (raíz + 01_Documentos)")
                    .color(egui::Color32::WHITE),
            )
            .fill(egui::Color32::from_rgb(35, 130, 75));
            if ui.add_enabled(!self.trabajando, btn_ord).clicked() {
                self.iniciar_descargas(ModoDescargas::Ordenar, None);
            }

            if ui
                .add_enabled(!self.trabajando, egui::Button::new("Ordenar solo raíz"))
                .clicked()
            {
                self.iniciar_descargas(ModoDescargas::SoloRaiz, None);
            }

            let puede_rev_desc = !self.trabajando && self.est_descargas.ultima_revertible.is_some();
            if ui
                .add_enabled(
                    puede_rev_desc,
                    egui::Button::new("Deshacer última ordenada (Revertir)"),
                )
                .clicked()
            {
                self.iniciar_descargas(ModoDescargas::Revertir, None);
            }

            if let Some(ult) = self.est_descargas.ultima_bitacora.clone() {
                if ui.button("Ver última bitácora").clicked() {
                    self.bit_origen = OrigenBitacora::Descargas;
                    self.pestana = Pestana::Bitacoras;
                    self.recargar_lista_bitacoras();
                    self.cargar_bitacora(ult);
                }
            }

            let lbl_vig = if self.vigilancia_activa {
                "Detener orden al descargar"
            } else {
                "Activar orden al descargar"
            };
            let btn_vig = if self.vigilancia_activa {
                egui::Button::new(lbl_vig)
            } else {
                egui::Button::new(egui::RichText::new(lbl_vig).color(egui::Color32::WHITE))
                    .fill(egui::Color32::from_rgb(40, 110, 180))
            };
            if ui
                .add_enabled(!self.trabajando && !self.refrescando, btn_vig)
                .clicked()
            {
                let ruta_desc = self.ruta_descargas.clone();
                let esta_activa = self.vigilancia_activa;
                if let Ok(exe) = std::env::current_exe() {
                    self.ejecutar_accion_aux(move || {
                        if esta_activa {
                            detener_vigilancia(&ruta_desc);
                            for _ in 0..20 {
                                if !vigilancia_activa(&ruta_desc) {
                                    break;
                                }
                                std::thread::sleep(std::time::Duration::from_millis(100));
                            }
                            match sys::deshabilitar_tarea(NOMBRE_TAREA_VIGILANCIA) {
                                Ok(()) => (
                                    "Orden automático al descargar detenido (y desactivado al inicio).".into(),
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
                                "Orden automático al descargar activado (corriendo en segundo plano e inicio de Windows).".into(),
                                false,
                                true,
                            )
                        }
                    });
                }
            }

            let lbl_tarea = if !self.info_tarea.existe {
                "Activar tarea lunes 09:00"
            } else if self.info_tarea.activa {
                "Pausar tarea automática"
            } else {
                "Reactivar tarea automática"
            };
            if ui
                .add_enabled(!self.trabajando && !self.refrescando, egui::Button::new(lbl_tarea))
                .clicked()
            {
                if let Ok(exe) = std::env::current_exe() {
                    self.ejecutar_accion_aux(move || match sys::alternar_tarea_programada(NOMBRE_TAREA, &exe) {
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

            if ui
                .add_enabled(
                    !self.trabajando && !self.refrescando,
                    egui::Button::new("Acceso directo Escritorio"),
                )
                .clicked()
            {
                if let Ok(exe) = std::env::current_exe() {
                    self.ejecutar_accion_aux(move || {
                        match sys::crear_acceso_directo_escritorio(&exe, "Ordenador de Archivos") {
                            Ok(p) => (format!("Acceso directo creado: {}", p.display()), false, false),
                            Err(e) => (e, true, false),
                        }
                    });
                }
            }
        });

        ui.add_space(8.0);
        self.ui_progreso_o_resumen(ui, true);
    }

    fn ui_documentos(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Carpeta objetivo:");
            ui.monospace(self.ruta_documentos.display().to_string());
            if ui.add_enabled(!self.trabajando, egui::Button::new("Cambiar...")).clicked() {
                if let Some(dir) = rfd::FileDialog::new()
                    .set_directory(&self.ruta_documentos)
                    .pick_folder()
                {
                    self.ruta_documentos = dir;
                    self.ultimo_resumen_docs = None;
                    self.refrescar_estados();
                }
            }
            if ui.add_enabled(!self.trabajando, egui::Button::new("Restablecer")).clicked() {
                self.ruta_documentos = sys::carpeta_documentos();
                self.ultimo_resumen_docs = None;
                self.refrescar_estados();
            }
            if ui.button("Abrir carpeta").clicked() {
                let _ = sys::abrir_en_explorador(&self.ruta_documentos);
            }
        });

        ui.add_space(6.0);
        ui.colored_label(
            egui::Color32::from_rgb(120, 195, 235),
            "Protegido: '01 PROYECTOS', Outlook, Virtual Machines, PowerShell, reparse points y carpetas con '_' o '00 - ' nunca se tocan.",
        );

        ui.add_space(6.0);
        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Estado: ").strong());
                ui.label(format!(
                    "{} elementos clasificables · {} sin regla (se quedan)",
                    self.est_documentos.pendientes_clasificar,
                    self.est_documentos.sin_clasificar
                ));
                ui.separator();
                if let Some(rev) = &self.est_documentos.ultima_revertible {
                    let nombre = rev
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("bitácora");
                    ui.label(format!("Última corrida revertible: {}", nombre));
                } else {
                    ui.label("Sin bitácoras pendientes por revertir");
                }
            });
        });

        ui.add_space(8.0);
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(!self.trabajando, egui::Button::new("Vista previa (Simular)"))
                .clicked()
            {
                self.iniciar_documentos(ModoDocumentos::Simular, None);
            }

            let btn_ord = egui::Button::new(
                egui::RichText::new("Ordenar Documentos ahora").color(egui::Color32::WHITE),
            )
            .fill(egui::Color32::from_rgb(35, 130, 75));
            if ui.add_enabled(!self.trabajando, btn_ord).clicked() {
                self.iniciar_documentos(ModoDocumentos::Ordenar, None);
            }

            let puede_revertir = !self.trabajando && self.est_documentos.ultima_revertible.is_some();
            if ui
                .add_enabled(
                    puede_revertir,
                    egui::Button::new("Deshacer última ordenada (Revertir)"),
                )
                .clicked()
            {
                self.iniciar_documentos(ModoDocumentos::Revertir, None);
            }

            if let Some(ult) = self.est_documentos.ultima_bitacora.clone() {
                if ui.button("Ver última bitácora").clicked() {
                    self.bit_origen = OrigenBitacora::Documentos;
                    self.pestana = Pestana::Bitacoras;
                    self.recargar_lista_bitacoras();
                    self.cargar_bitacora(ult);
                }
            }
        });

        ui.add_space(8.0);
        self.ui_progreso_o_resumen(ui, false);
    }

    fn ui_progreso_o_resumen(&mut self, ui: &mut egui::Ui, es_descargas: bool) {
        if self.trabajando {
            egui::Frame::group(ui.style()).show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(egui::RichText::new("Ejecutando...").strong());
                });
                ui.separator();
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    for linea in &self.logs_en_vivo {
                        ui.monospace(linea);
                    }
                });
            });
            return;
        }

        let resumen_opt = if es_descargas {
            self.ultimo_resumen_desc.clone()
        } else {
            self.ultimo_resumen_docs.clone()
        };

        let Some(res) = resumen_opt else {
            ui.vertical_centered(|ui| {
                ui.add_space(32.0);
                ui.label(
                    egui::RichText::new(
                        "Pulsa 'Vista previa (Simular)' para ver exactamente qué se movería antes de aplicar cambios.",
                    )
                    .color(egui::Color32::GRAY),
                );
            });
            return;
        };

        if let Some(err) = &res.mensaje_error {
            ui.colored_label(egui::Color32::from_rgb(235, 95, 95), format!("Error: {}", err));
            return;
        }

        egui::Frame::group(ui.style()).show(ui, |ui| {
            ui.horizontal_wrapped(|ui| {
                let titulo = if res.simulacion {
                    format!("VISTA PREVIA: {} cambios propuestos", res.cambios)
                } else {
                    format!("COMPLETADO: {} cambios aplicados", res.cambios)
                };
                let col = if res.errores > 0 {
                    egui::Color32::from_rgb(240, 180, 70)
                } else if res.simulacion {
                    egui::Color32::from_rgb(240, 200, 90)
                } else {
                    egui::Color32::from_rgb(100, 215, 130)
                };
                ui.colored_label(col, egui::RichText::new(titulo).strong());
                ui.separator();
                ui.label(format!("Errores: {}", res.errores));
                ui.separator();
                ui.label(format!("Tiempo: {} s", res.segundos));

                if res.simulacion && res.cambios > 0 {
                    ui.separator();
                    let btn = egui::Button::new(
                        egui::RichText::new("Aplicar estos cambios ahora")
                            .color(egui::Color32::WHITE),
                    )
                    .fill(egui::Color32::from_rgb(35, 130, 75));
                    if ui.add(btn).clicked() {
                        if es_descargas {
                            self.iniciar_descargas(ModoDescargas::Ordenar, None);
                        } else {
                            self.iniciar_documentos(ModoDocumentos::Ordenar, None);
                        }
                    }
                }

                if let Some(bp) = &res.bitacora {
                    ui.separator();
                    if ui.button("Ver bitácora generada").clicked() {
                        self.bit_origen = if es_descargas {
                            OrigenBitacora::Descargas
                        } else {
                            OrigenBitacora::Documentos
                        };
                        self.pestana = Pestana::Bitacoras;
                        self.recargar_lista_bitacoras();
                        self.cargar_bitacora(bp.clone());
                    }
                }
            });

            if !res.conteo.is_empty() {
                ui.add_space(4.0);
                ui.horizontal_wrapped(|ui| {
                    for (k, v) in &res.conteo {
                        ui.label(
                            egui::RichText::new(format!("[{}: {}]", k, v))
                                .small()
                                .color(egui::Color32::LIGHT_GRAY),
                        );
                    }
                });
            }
        });

        if !res.sin_clasificar.is_empty() {
            ui.collapsing(
                format!(
                    "Sin clasificar ({}) — se quedan en su lugar",
                    res.sin_clasificar.len()
                ),
                |ui| {
                    egui::ScrollArea::vertical().max_height(120.0).show(ui, |ui| {
                        for s in &res.sin_clasificar {
                            ui.monospace(format!("  • {}", s));
                        }
                    });
                },
            );
        }

        ui.add_space(6.0);
        ui.horizontal(|ui| {
            ui.label("Filtrar detalle:");
            ui.text_edit_singleline(&mut self.filtro_movimientos);
            if !self.filtro_movimientos.is_empty() && ui.button("Limpiar").clicked() {
                self.filtro_movimientos.clear();
            }
        });
        ui.add_space(4.0);

        let q = self.filtro_movimientos.to_lowercase();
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
            ui.label("No hay movimientos para mostrar.");
            return;
        }

        let avail = ui.available_height().max(180.0);
        TableBuilder::new(ui)
            .striped(true)
            .resizable(true)
            .max_scroll_height(avail)
            .column(Column::initial(130.0).at_least(90.0))
            .column(Column::initial(260.0).at_least(120.0))
            .column(Column::initial(280.0).at_least(120.0))
            .column(Column::remainder().at_least(90.0))
            .header(22.0, |mut header| {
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
                body.rows(20.0, filtrados.len(), |mut row| {
                    let m = filtrados[row.index()];
                    row.col(|ui| {
                        ui.label(&m.accion);
                    });
                    row.col(|ui| {
                        ui.label(&m.origen);
                    });
                    row.col(|ui| {
                        ui.label(&m.destino);
                    });
                    row.col(|ui| {
                        ui.label(&m.nota);
                    });
                });
            });
    }

    fn ui_bitacoras(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.label("Origen:");
            if ui
                .selectable_label(self.bit_origen == OrigenBitacora::Descargas, "Descargas")
                .clicked()
            {
                self.bit_origen = OrigenBitacora::Descargas;
                self.recargar_lista_bitacoras();
            }
            if ui
                .selectable_label(self.bit_origen == OrigenBitacora::Documentos, "Documentos")
                .clicked()
            {
                self.bit_origen = OrigenBitacora::Documentos;
                self.recargar_lista_bitacoras();
            }
            ui.separator();
            ui.label("Filtrar filas:");
            ui.text_edit_singleline(&mut self.bit_filtro);

            if let Some(sel) = &self.bit_seleccionada.clone() {
                let ya_rev = sel
                    .file_name()
                    .and_then(|s| s.to_str())
                    .map(|n| n.ends_with("_REVERTIDA.csv"))
                    .unwrap_or(true);
                if !ya_rev
                    && ui
                        .add_enabled(!self.trabajando, egui::Button::new("Revertir esta bitácora"))
                        .clicked()
                {
                    match self.bit_origen {
                        OrigenBitacora::Descargas => {
                            self.pestana = Pestana::Descargas;
                            self.iniciar_descargas(ModoDescargas::Revertir, Some(sel.clone()));
                        }
                        OrigenBitacora::Documentos => {
                            self.pestana = Pestana::Documentos;
                            self.iniciar_documentos(ModoDocumentos::Revertir, Some(sel.clone()));
                        }
                    }
                }
            }
        });

        ui.separator();
        ui.columns(2, |cols| {
            cols[0].set_max_width(290.0);
            cols[0].heading("Archivos CSV");
            if self.bit_lista.is_empty() {
                cols[0].label("Todavía no hay bitácoras en esta carpeta.");
            } else {
                egui::ScrollArea::vertical().show(&mut cols[0], |ui| {
                    let lista = self.bit_lista.clone();
                    for b in lista {
                        let selected = self.bit_seleccionada.as_ref() == Some(&b.path);
                        let label = if b.revertida {
                            format!("{} [revertida]", b.nombre)
                        } else {
                            b.nombre.clone()
                        };
                        if ui.selectable_label(selected, label).clicked() {
                            self.cargar_bitacora(b.path);
                        }
                    }
                });
            }

            if let Some(err) = &self.bit_error {
                cols[1].colored_label(egui::Color32::RED, err);
            } else {
                let q = self.bit_filtro.to_lowercase();
                let filas: Vec<&RegistroBitacora> = self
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

                cols[1].label(format!("Registros mostrados: {}", filas.len()));
                let avail = cols[1].available_height().max(220.0);
                TableBuilder::new(&mut cols[1])
                    .striped(true)
                    .resizable(true)
                    .max_scroll_height(avail)
                    .column(Column::initial(120.0).at_least(80.0))
                    .column(Column::initial(200.0).at_least(100.0))
                    .column(Column::initial(220.0).at_least(100.0))
                    .column(Column::remainder().at_least(80.0))
                    .header(22.0, |mut header| {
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
                        body.rows(20.0, filas.len(), |mut row| {
                            let r = filas[row.index()];
                            row.col(|ui| {
                                ui.label(&r.accion);
                            });
                            row.col(|ui| {
                                ui.label(&r.origen);
                            });
                            row.col(|ui| {
                                ui.label(&r.destino);
                            });
                            row.col(|ui| {
                                ui.label(&r.nota);
                            });
                        });
                    });
            }
        });
    }
}
