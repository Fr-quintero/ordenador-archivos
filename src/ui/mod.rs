mod bitacoras_tab;
mod descargas_tab;
mod documentos_tab;
mod theme;
mod widgets;

use crate::core::bitacora::{leer_bitacora, listar_bitacoras, ArchivoBitacora, RegistroBitacora};
use crate::core::common::ResumenEjecucion;
use crate::core::config::{
    cargar_config_si_existe, config_path_default, guardar_config, AppConfig,
};
use crate::core::descargas::{
    ejecutar_descargas, obtener_estado_descargas, vigilancia_activa, EstadoDescargas,
    ModoDescargas, OpcionesDescargas, REP_DIR,
};
use crate::core::documentos::{
    dir_bitacoras, ejecutar_documentos, obtener_estado_documentos_con_config, EstadoDocumentos,
    ModoDocumentos, OpcionesDocumentos,
};
use crate::core::drive;
use crate::sys::{self, InfoTarea};
use eframe::egui;
use std::path::PathBuf;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use theme::{aplicar_tema, TEXT_OK, TEXT_WARN};
use widgets::banner_aviso;

pub const NOMBRE_TAREA: &str = "Ordenar Descargas";
pub const NOMBRE_TAREA_VIGILANCIA: &str = "Vigilar Descargas";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pestana {
    Descargas,
    Documentos,
    Bitacoras,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OrigenBitacora {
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
        config_cargada: Option<Box<AppConfig>>,
        config_error: Option<String>,
    },
    Aviso {
        mensaje: String,
        es_error: bool,
        refrescar: bool,
    },
}

pub struct OrdenadorApp {
    pub pestana: Pestana,
    pub ruta_descargas: PathBuf,
    pub ruta_documentos: PathBuf,
    pub estado_json_descargas: PathBuf,
    pub config_path: PathBuf,
    pub config: AppConfig,
    pub config_error: Option<String>,
    pub sin_drive: bool,

    pub drive_abierto: bool,
    pub info_tarea: InfoTarea,
    pub info_tarea_vigilancia: InfoTarea,
    pub vigilancia_activa: bool,
    pub est_descargas: EstadoDescargas,
    pub est_documentos: EstadoDocumentos,

    pub trabajando: bool,
    pub refrescando: bool,
    pub logs_en_vivo: Vec<String>,
    rx_trabajo: Option<Receiver<MensajeTrabajo>>,
    rx_aux: Option<Receiver<MensajeAux>>,

    pub ultimo_resumen_desc: Option<ResumenEjecucion>,
    pub ultimo_resumen_docs: Option<ResumenEjecucion>,
    pub filtro_movimientos: String,
    pub aviso_ui: Option<(String, bool)>,

    pub bit_origen: OrigenBitacora,
    pub bit_lista: Vec<ArchivoBitacora>,
    pub bit_seleccionada: Option<PathBuf>,
    pub bit_filas: Vec<RegistroBitacora>,
    pub bit_filtro: String,
    pub bit_error: Option<String>,
}

impl OrdenadorApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Self {
        aplicar_tema(&cc.egui_ctx);

        let ruta_descargas = sys::carpeta_descargas();
        let ruta_documentos = sys::carpeta_documentos();
        let estado_json_descargas = estado_json_default();
        let config_path = config_path_default();
        let (config, config_error) = match cargar_config_si_existe(Some(&config_path)) {
            Ok(c) => (c, None),
            Err(e) => (AppConfig::default(), Some(e)),
        };
        let aviso_inicial = config_error.as_ref().map(|e| (e.clone(), true));

        let mut app = Self {
            pestana: Pestana::Descargas,
            ruta_descargas,
            ruta_documentos,
            estado_json_descargas,
            config_path,
            config,
            config_error,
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
            aviso_ui: aviso_inicial,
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

    pub fn refrescar_estados(&mut self) {
        if self.refrescando {
            return;
        }
        let (cfg_opt, mut cfg_err) = match cargar_config_si_existe(Some(&self.config_path)) {
            Ok(c) => {
                self.config = c.clone();
                (Some(c), None)
            }
            Err(e) => (None, Some(e)),
        };
        self.refrescando = true;
        let ruta_desc = self.ruta_descargas.clone();
        let ruta_docs = self.ruta_documentos.clone();
        let estado_json = self.estado_json_descargas.clone();
        let cfg_docs = self.config.documentos.clone();
        let (tx, rx) = mpsc::channel();
        self.rx_aux = Some(rx);

        thread::spawn(move || {
            let est_descargas = obtener_estado_descargas(&ruta_desc, Some(&estado_json));
            let est_documentos = match obtener_estado_documentos_con_config(&ruta_docs, &cfg_docs) {
                Ok(e) => e,
                Err(err) => {
                    if cfg_err.is_none() {
                        cfg_err = Some(err);
                    }
                    EstadoDocumentos {
                        pendientes_clasificar: 0,
                        sin_clasificar: 0,
                        ultima_bitacora: None,
                        ultima_revertible: None,
                    }
                }
            };
            let drive_abierto = drive::esta_abierto();
            let info_tarea = sys::consultar_tarea_programada(NOMBRE_TAREA);
            let info_tarea_vigilancia = sys::consultar_tarea_programada(NOMBRE_TAREA_VIGILANCIA);
            let vig_activa = vigilancia_activa(&ruta_desc);
            let _ = tx.send(MensajeAux::Estados {
                est_descargas: Box::new(est_descargas),
                est_documentos: Box::new(est_documentos),
                drive_abierto,
                info_tarea,
                info_tarea_vigilancia,
                vigilancia_activa: vig_activa,
                config_cargada: cfg_opt.map(Box::new),
                config_error: cfg_err,
            });
        });
    }

    pub fn ejecutar_accion_aux(
        &mut self,
        f: impl FnOnce() -> (String, bool, bool) + Send + 'static,
    ) {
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

    pub fn recargar_lista_bitacoras(&mut self) {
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

    pub fn cargar_bitacora(&mut self, path: PathBuf) {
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

    pub fn iniciar_descargas(
        &mut self,
        modo: ModoDescargas,
        bitacora: Option<PathBuf>,
        confirmar_sin_hash: bool,
    ) {
        if self.trabajando {
            return;
        }
        if let Some(err) = &self.config_error {
            self.aviso_ui = Some((err.clone(), true));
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
            confirmar_sin_hash,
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

    pub fn iniciar_documentos(
        &mut self,
        modo: ModoDocumentos,
        bitacora: Option<PathBuf>,
        confirmar_sin_hash: bool,
    ) {
        if self.trabajando {
            return;
        }
        if let Some(err) = &self.config_error {
            self.aviso_ui = Some((err.clone(), true));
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
            confirmar_sin_hash,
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
                    config_cargada,
                    config_error,
                } => {
                    self.est_descargas = *est_descargas;
                    self.est_documentos = *est_documentos;
                    self.drive_abierto = drive_abierto;
                    self.info_tarea = info_tarea;
                    self.info_tarea_vigilancia = info_tarea_vigilancia;
                    self.vigilancia_activa = vigilancia_activa;
                    if let Some(c) = config_cargada {
                        self.config = *c;
                    }
                    self.config_error = config_error.clone();
                    if let Some(err) = config_error {
                        self.aviso_ui = Some((err, true));
                    }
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
                        .add_enabled(
                            !self.trabajando && !self.refrescando,
                            egui::Button::new(lbl_act),
                        )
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
                        ("Drive: abierto", TEXT_WARN)
                    } else {
                        ("Drive: cerrado", TEXT_OK)
                    };
                    ui.colored_label(drive_col, drive_txt);
                });
            });
            ui.add_space(6.0);
        });

        egui::CentralPanel::default().show(ctx, |ui| {
            banner_aviso(ui, &mut self.aviso_ui);
            match self.pestana {
                Pestana::Descargas => descargas_tab::ui_descargas(self, ui),
                Pestana::Documentos => documentos_tab::ui_documentos(self, ui),
                Pestana::Bitacoras => bitacoras_tab::ui_bitacoras(self, ui),
            }
        });
    }
}
