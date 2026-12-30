use crate::core::common::{es_descarga_en_curso, mutex_name_for_root};
use crate::core::config::ConfigDescargas;
use crate::core::descargas::{ejecutar_descargas, ModoDescargas, OpcionesDescargas, CATS};
use crate::sys;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

#[derive(Debug, Clone)]
pub struct OpcionesVigilancia {
    pub root: PathBuf,
    pub sin_drive: bool,
    pub estado_path: Option<PathBuf>,
    pub config: Option<ConfigDescargas>,
    pub notificar: bool,
    pub debounce_seg_override: Option<u64>,
}

pub fn watcher_mutex_name(root: &Path) -> String {
    mutex_name_for_root("VigilarDescargas", root)
}

pub fn watcher_stop_event_name(root: &Path) -> String {
    mutex_name_for_root("VigilarDescargasStop", root)
}

pub fn vigilancia_activa(root: &Path) -> bool {
    sys::mutex_esta_activo(&watcher_mutex_name(root))
}

pub fn detener_vigilancia(root: &Path) -> bool {
    sys::StopEvent::signal_existing(&watcher_stop_event_name(root))
}

fn hay_listos_para_ordenar(root: &Path, excluidas: &[String]) -> bool {
    let Ok(entries) = fs::read_dir(sys::ruta_larga(root)) else {
        return false;
    };
    for ent in entries.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        let upper = name.to_ascii_uppercase();
        if CATS.iter().any(|c| c.eq_ignore_ascii_case(&name))
            || excluidas.iter().any(|e| e.eq_ignore_ascii_case(&name))
            || name.eq_ignore_ascii_case("desktop.ini")
            || lower.starts_with(".tmp.drive")
            || lower.starts_with("00 - ")
            || upper.contains("ORDENAR")
        {
            continue;
        }
        let path = sys::sin_prefijo(&ent.path());
        if sys::es_reparse_point(&path) {
            continue;
        }
        let Ok(meta) = ent.metadata() else {
            continue;
        };
        if meta.is_dir() {
            if !name.starts_with('.') && !name.starts_with('_') {
                return true;
            }
        } else if !es_descarga_en_curso(&name) && !sys::esta_en_uso(&path) {
            return true;
        }
    }
    false
}

/// Observa `opts.root` con eventos del SO y ordena automáticamente al detectar descargas nuevas tras estabilizarse.
pub fn vigilar_descargas(opts: &OpcionesVigilancia, on_log: &dyn Fn(&str)) -> Result<(), String> {
    let root = sys::normalizar_raiz(&opts.root);
    if !sys::ruta_larga(&root).exists() {
        return Err(format!("No existe la carpeta: {}", root.display()));
    }

    let mutex_name = watcher_mutex_name(&root);
    let mutex = sys::RunMutex::try_acquire(&mutex_name);
    if !mutex.is_acquired() {
        return Err("Ya hay una vigilancia de Descargas activa para esta carpeta.".into());
    }

    let stop_name = watcher_stop_event_name(&root);
    let stop_event = sys::StopEvent::create_reset(&stop_name);
    let watcher = sys::DirWatcher::new(&root)?;
    let cfg = opts.config.clone().unwrap_or_default();
    let debounce_secs = opts
        .debounce_seg_override
        .unwrap_or(cfg.vigilar_debounce_seg)
        .max(1);
    let debounce = Duration::from_secs(debounce_secs);

    on_log(&format!(
        "Vigilando '{}' (espera {} s tras cada descarga nueva)...",
        root.display(),
        debounce_secs
    ));

    let mut pendiente_desde: Option<Instant> = if hay_listos_para_ordenar(&root, &cfg.excluidas) {
        Some(Instant::now())
    } else {
        None
    };

    loop {
        match watcher.wait(stop_event.as_ref(), 1000) {
            sys::WatchWait::Stopped => {
                on_log("Vigilancia detenida por solicitud del usuario.");
                break;
            }
            sys::WatchWait::Changed => {
                pendiente_desde = Some(Instant::now());
            }
            sys::WatchWait::Timeout => {}
            sys::WatchWait::Error => {
                std::thread::sleep(Duration::from_secs(2));
            }
        }

        if let Some(t0) = pendiente_desde {
            if t0.elapsed() >= debounce {
                if hay_listos_para_ordenar(&root, &cfg.excluidas) {
                    on_log("Nuevos archivos detectados en Descargas; ordenando...");
                    let res = ejecutar_descargas(
                        &OpcionesDescargas {
                            root: root.clone(),
                            modo: ModoDescargas::Ordenar,
                            sin_drive: opts.sin_drive || cfg.vigilar_omitir_drive,
                            origen_corrida: "vigilancia".into(),
                            estado_path: opts.estado_path.clone(),
                            bitacora_a_revertir: None,
                            confirmar_sin_hash: false,
                            config: Some(cfg.clone()),
                        },
                        on_log,
                    );
                    if opts.notificar {
                        if let Some(err) = &res.mensaje_error {
                            sys::notificar_windows("Vigilar Descargas: error", err);
                        } else if res.errores > 0 {
                            sys::notificar_windows(
                                "Descargas ordenadas con avisos",
                                &format!(
                                    "{} cambios y {} errores. Revisa la bitácora.",
                                    res.cambios, res.errores
                                ),
                            );
                        } else if res.cambios > 0 {
                            sys::notificar_windows(
                                "Descargas ordenadas automáticamente",
                                &format!("{} cambios en {} s.", res.cambios, res.segundos),
                            );
                        }
                    }
                    watcher.drain_pending();
                }
                pendiente_desde = None;
            }
        }
    }

    Ok(())
}
