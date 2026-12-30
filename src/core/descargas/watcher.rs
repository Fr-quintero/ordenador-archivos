use crate::core::common::{es_descarga_en_curso, mutex_name_for_root};
use crate::core::config::ConfigDescargas;
use crate::core::descargas::{ejecutar_descargas, ModoDescargas, OpcionesDescargas, CATS};
use crate::sys;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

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

#[derive(Debug, Clone, PartialEq, Eq)]
struct FirmaEntrada {
    tamano: u64,
    modificado: Option<SystemTime>,
    es_dir: bool,
}

#[derive(Debug, Default)]
struct RastreadorEstabilidad {
    observados: HashMap<PathBuf, (FirmaEntrada, Instant)>,
}

impl RastreadorEstabilidad {
    /// Toma una nueva muestra de los candidatos en `root`. Si tamaño o fecha cambian, reinicia su reloj.
    fn actualizar(&mut self, root: &Path, excluidas: &[String], ahora: Instant) {
        let Ok(entries) = fs::read_dir(sys::ruta_larga(root)) else {
            self.observados.clear();
            return;
        };

        let mut presentes = HashSet::new();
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
                if name.starts_with('.') || name.starts_with('_') {
                    continue;
                }
            } else if es_descarga_en_curso(&name) {
                continue;
            }

            let firma = FirmaEntrada {
                tamano: meta.len(),
                modificado: meta.modified().ok(),
                es_dir: meta.is_dir(),
            };
            presentes.insert(path.clone());
            match self.observados.get_mut(&path) {
                Some((prev_firma, estable_desde)) => {
                    if *prev_firma != firma {
                        *prev_firma = firma;
                        *estable_desde = ahora;
                    }
                }
                None => {
                    self.observados.insert(path, (firma, ahora));
                }
            }
        }

        self.observados.retain(|k, _| presentes.contains(k));
    }

    fn tiene_pendientes(&self) -> bool {
        !self.observados.is_empty()
    }

    /// Devuelve `true` si al menos una entrada mantuvo firma idéntica por `debounce` y no está en uso.
    fn hay_estable_y_listo(&self, ahora: Instant, debounce: Duration) -> bool {
        self.observados.iter().any(|(path, (firma, desde))| {
            ahora.saturating_duration_since(*desde) >= debounce
                && (firma.es_dir || !sys::esta_en_uso(path))
        })
    }

    fn limpiar(&mut self) {
        self.observados.clear();
    }
}

/// Observa `opts.root` con eventos del SO y ordena automáticamente al detectar descargas nuevas tras estabilizarse en 2 pasadas.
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
        "Vigilando '{}' (espera {} s de estabilidad tras cada descarga nueva)...",
        root.display(),
        debounce_secs
    ));

    let mut rastreador = RastreadorEstabilidad::default();
    rastreador.actualizar(&root, &cfg.excluidas, Instant::now());

    loop {
        let wait_ms = if rastreador.tiene_pendientes() {
            (debounce.as_millis() as u64 / 2).clamp(150, 500) as u32
        } else {
            1000
        };
        match watcher.wait(stop_event.as_ref(), wait_ms) {
            sys::WatchWait::Stopped => {
                on_log("Vigilancia detenida por solicitud del usuario.");
                break;
            }
            sys::WatchWait::Changed | sys::WatchWait::Timeout => {
                rastreador.actualizar(&root, &cfg.excluidas, Instant::now());
            }
            sys::WatchWait::Error => {
                std::thread::sleep(Duration::from_secs(2));
                rastreador.actualizar(&root, &cfg.excluidas, Instant::now());
            }
        }

        if rastreador.hay_estable_y_listo(Instant::now(), debounce) {
            on_log("Nuevos archivos estabilizados en Descargas; ordenando...");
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
            rastreador.limpiar();
            rastreador.actualizar(&root, &cfg.excluidas, Instant::now());
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_rastreador_estabilidad_requiere_dos_pasadas_sin_cambios() {
        let base = std::env::temp_dir().join(format!("ord_watch_stab_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let archivo = base.join("reporte.pdf");
        fs::write(&archivo, b"parte1").unwrap();

        let debounce = Duration::from_secs(1);
        let t0 = Instant::now();
        let mut rastreador = RastreadorEstabilidad::default();
        rastreador.actualizar(&base, &[], t0);
        assert!(rastreador.tiene_pendientes());
        assert!(!rastreador.hay_estable_y_listo(t0, debounce));

        // El archivo sigue creciendo antes de cumplir debounce: debe reiniciar su reloj.
        std::thread::sleep(Duration::from_millis(50));
        fs::write(&archivo, b"parte1_y_parte2").unwrap();
        let t1 = t0 + Duration::from_millis(600);
        rastreador.actualizar(&base, &[], t1);
        assert!(!rastreador.hay_estable_y_listo(t0 + Duration::from_millis(1100), debounce));

        // Sin más cambios tras cumplirse `debounce` desde t1: pasa a estar listo.
        let t2 = t1 + Duration::from_millis(1050);
        rastreador.actualizar(&base, &[], t2);
        assert!(rastreador.hay_estable_y_listo(t2, debounce));

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn test_watcher_espera_estabilidad_archivo_en_crecimiento() {
        let base = std::env::temp_dir().join(format!("ord_watch_live_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let root_thr = base.clone();
        let handle = std::thread::spawn(move || {
            vigilar_descargas(
                &OpcionesVigilancia {
                    root: root_thr,
                    sin_drive: true,
                    estado_path: None,
                    config: None,
                    notificar: false,
                    debounce_seg_override: Some(1),
                },
                &|_| {},
            )
        });

        // Esperar a que el vigilante adquiera el mutex.
        for _ in 0..30 {
            if vigilancia_activa(&base) {
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(vigilancia_activa(&base));

        let doc = base.join("entrega.pdf");
        let esperado = base.join("01_Documentos").join("PDF").join("entrega.pdf");
        fs::write(&doc, b"chunk1").unwrap();
        std::thread::sleep(Duration::from_millis(350));
        fs::write(&doc, b"chunk1_chunk2").unwrap();
        std::thread::sleep(Duration::from_millis(350));
        // Mientras sigue creciendo no debe haberse movido aún a 01_Documentos.
        assert!(doc.exists());
        assert!(!esperado.exists());

        // Dejar estabilizar (> 1s + ciclo).
        let mut movido = false;
        for _ in 0..60 {
            if esperado.exists() {
                movido = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        detener_vigilancia(&base);
        let res = handle.join().unwrap();
        assert!(res.is_ok(), "Watcher retornó error: {:?}", res);
        assert!(
            movido,
            "El archivo estabilizado debió moverse a 01_Documentos\\PDF"
        );
        assert_eq!(fs::read(&esperado).unwrap(), b"chunk1_chunk2");

        let _ = fs::remove_dir_all(&base);
    }
}
