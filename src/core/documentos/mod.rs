mod plan;

use crate::core::bitacora::{
    listar_bitacoras, ruta_bitacora_unica, EscritorBitacora, RegistroBitacora,
};
use crate::core::common::{
    clave_ruta, md5_archivo_exacto, mover_seguro_libre, mutex_name_for_root,
    nombre_libre_con_ocupados, MovimientoPlaneado, ResumenEjecucion,
};
use crate::core::config::ConfigDocumentos;
use crate::core::drive::DriveGuard;
use crate::core::reversion::{ejecutar_reversion_desde_bitacora, ParamsReversion};
use crate::sys;
use chrono::Local;
use plan::calcular_plan;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoDocumentos {
    Simular,
    Ordenar,
    Revertir,
}

#[derive(Debug, Clone)]
pub struct OpcionesDocumentos {
    pub root: PathBuf,
    pub modo: ModoDocumentos,
    pub sin_drive: bool,
    pub bitacora_a_revertir: Option<PathBuf>,
    pub confirmar_sin_hash: bool,
    pub config: Option<ConfigDocumentos>,
}

#[derive(Debug, Clone)]
pub struct EstadoDocumentos {
    pub pendientes_clasificar: usize,
    pub sin_clasificar: usize,
    pub ultima_bitacora: Option<PathBuf>,
    pub ultima_revertible: Option<PathBuf>,
}

pub fn dir_bitacoras(root: &Path) -> PathBuf {
    root.join("_Ordenar").join("bitacoras")
}

pub fn obtener_estado_documentos_con_config(
    root: &Path,
    cfg: &ConfigDocumentos,
) -> Result<EstadoDocumentos, String> {
    let (plan, sin_clasificar) = if sys::ruta_larga(root).exists() {
        calcular_plan(root, cfg)?
    } else {
        (Vec::new(), Vec::new())
    };
    let bit_dir = dir_bitacoras(root);
    let bitacoras = listar_bitacoras(&bit_dir);
    let ultima_bitacora = bitacoras.first().map(|b| b.path.clone());
    let ultima_revertible = bitacoras
        .iter()
        .find(|b| !b.revertida)
        .map(|b| b.path.clone());

    Ok(EstadoDocumentos {
        pendientes_clasificar: plan.len(),
        sin_clasificar: sin_clasificar.len(),
        ultima_bitacora,
        ultima_revertible,
    })
}

#[allow(dead_code)]
pub fn obtener_estado_documentos(root: &Path) -> EstadoDocumentos {
    obtener_estado_documentos_con_config(root, &ConfigDocumentos::default()).unwrap_or(
        EstadoDocumentos {
            pendientes_clasificar: 0,
            sin_clasificar: 0,
            ultima_bitacora: None,
            ultima_revertible: None,
        },
    )
}

pub fn ejecutar_documentos(opts: &OpcionesDocumentos, on_log: &dyn Fn(&str)) -> ResumenEjecucion {
    let t0 = Instant::now();
    let root = sys::normalizar_raiz(&opts.root);
    if !sys::ruta_larga(&root).exists() {
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDocumentos::Simular,
            cambios: 0,
            errores: 1,
            segundos: 0,
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some(format!("No existe la carpeta: {}", root.display())),
        };
    }

    let mutex_name = mutex_name_for_root("OrdenarDocumentos", &root);
    let mutex = sys::RunMutex::try_acquire(&mutex_name);
    if !mutex.is_acquired() {
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDocumentos::Simular,
            cambios: 0,
            errores: 1,
            segundos: 0,
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some("Ya hay otra operación de Documentos en curso.".into()),
        };
    }

    let cfg = opts.config.clone().unwrap_or_default();

    if opts.modo == ModoDocumentos::Revertir {
        return ejecutar_reversion(&root, opts, &cfg, t0, on_log);
    }

    let simular = opts.modo == ModoDocumentos::Simular;
    on_log("Analizando elementos en Documentos (carpetas protegidas intactas)...");
    let (plan, sin_clasificar) = match calcular_plan(&root, &cfg) {
        Ok(p) => p,
        Err(err) => {
            on_log(&format!("ERROR: {}", err));
            return ResumenEjecucion {
                simulacion: simular,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: None,
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar: vec![],
                mensaje_error: Some(err),
            };
        }
    };

    let mut ocupados_sim = HashSet::new();
    let movimientos: Vec<MovimientoPlaneado> = plan
        .iter()
        .map(|p| {
            let dest_est = nombre_libre_con_ocupados(&p.destino, Some(&ocupados_sim))
                .unwrap_or_else(|_| p.destino.clone());
            ocupados_sim.insert(clave_ruta(&dest_est));
            let mut nota = p.motivo.clone();
            if dest_est != p.destino {
                nota.push_str(";renombrado_por_colision");
            }
            MovimientoPlaneado {
                accion: "MOVER".into(),
                origen: p
                    .origen
                    .strip_prefix(&root)
                    .unwrap_or(&p.origen)
                    .to_string_lossy()
                    .trim_start_matches(['\\', '/'])
                    .to_string(),
                destino: dest_est
                    .strip_prefix(&root)
                    .unwrap_or(&dest_est)
                    .to_string_lossy()
                    .trim_start_matches(['\\', '/'])
                    .to_string(),
                nota,
            }
        })
        .collect();

    if simular || plan.is_empty() {
        return ResumenEjecucion {
            simulacion: simular,
            cambios: movimientos.len(),
            errores: 0,
            segundos: t0.elapsed().as_secs(),
            bitacora: None,
            movimientos,
            conteo: vec![("MOVER".into(), plan.len())],
            sin_clasificar,
            mensaje_error: None,
        };
    }

    let bdir = dir_bitacoras(&root);
    let bpath = ruta_bitacora_unica(&bdir);
    let mut escritor = match EscritorBitacora::crear(&bpath) {
        Ok(w) => w,
        Err(err) => {
            on_log(&format!("ERROR: {}", err));
            return ResumenEjecucion {
                simulacion: false,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: None,
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar,
                mensaje_error: Some(err),
            };
        }
    };

    let _drive_guard = match DriveGuard::suspender_si_activo(!opts.sin_drive, on_log) {
        Ok(g) => g,
        Err(err) => {
            drop(escritor);
            let _ = fs::remove_file(sys::ruta_larga(&bpath));
            return ResumenEjecucion {
                simulacion: false,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: None,
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar,
                mensaje_error: Some(err),
            };
        }
    };

    let mut mov_reales = Vec::new();
    let mut ok = 0usize;
    let mut err_count = 0usize;
    let mut ocupados = HashSet::new();
    let mut error_fatal: Option<String> = None;

    for item in &plan {
        let fecha = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let is_dir = fs::metadata(sys::ruta_larga(&item.origen))
            .map(|m| m.is_dir())
            .unwrap_or(false);
        if !is_dir && sys::esta_en_uso(&item.origen) {
            on_log(&format!("EN USO (se salta): {}", item.origen.display()));
            let reg = RegistroBitacora {
                fecha,
                accion: "EN_USO".into(),
                origen: item.origen.to_string_lossy().to_string(),
                destino: String::new(),
                nota: "archivo abierto en otro programa".into(),
                tamano: None,
                hash_md5: String::new(),
            };
            if let Err(e) = escritor.registrar(&reg) {
                error_fatal = Some(e);
                err_count += 1;
                break;
            }
            err_count += 1;
            continue;
        }

        let (tamano, hash_md5) = if is_dir {
            (None, "DIR".to_string())
        } else {
            match md5_archivo_exacto(&item.origen) {
                Ok((sz, h)) => (Some(sz), h),
                Err(e) => {
                    on_log(&format!("ERROR: {}", e));
                    let reg = RegistroBitacora {
                        fecha,
                        accion: "ERROR".into(),
                        origen: item.origen.to_string_lossy().to_string(),
                        destino: item.destino.to_string_lossy().to_string(),
                        nota: e.replace(';', ","),
                        tamano: None,
                        hash_md5: String::new(),
                    };
                    if let Err(ew) = escritor.registrar(&reg) {
                        error_fatal = Some(ew);
                        err_count += 1;
                        break;
                    }
                    err_count += 1;
                    continue;
                }
            }
        };

        match mover_seguro_libre(&item.origen, &item.destino, Some(&ocupados)) {
            Ok(dest) => {
                ocupados.insert(clave_ruta(&dest));
                let mut nota = item.motivo.clone();
                if dest != item.destino {
                    nota.push_str(";renombrado_por_colision");
                }
                let orig_s = item.origen.to_string_lossy().to_string();
                let dest_s = dest.to_string_lossy().to_string();
                let reg = RegistroBitacora {
                    fecha,
                    accion: "MOVER".into(),
                    origen: orig_s,
                    destino: dest_s,
                    nota: nota.clone(),
                    tamano,
                    hash_md5,
                };
                if let Err(ew) = escritor.registrar(&reg) {
                    error_fatal = Some(format!(
                        "Error registrando en bitácora tras mover '{}': {}",
                        item.origen.display(),
                        ew
                    ));
                    err_count += 1;
                    break;
                }
                mov_reales.push(MovimientoPlaneado {
                    accion: "MOVER".into(),
                    origen: item
                        .origen
                        .strip_prefix(&root)
                        .unwrap_or(&item.origen)
                        .to_string_lossy()
                        .trim_start_matches(['\\', '/'])
                        .to_string(),
                    destino: dest
                        .strip_prefix(&root)
                        .unwrap_or(&dest)
                        .to_string_lossy()
                        .trim_start_matches(['\\', '/'])
                        .to_string(),
                    nota,
                });
                ok += 1;
            }
            Err(e) => {
                on_log(&format!("ERROR: {}", e));
                let reg = RegistroBitacora {
                    fecha,
                    accion: "ERROR".into(),
                    origen: item.origen.to_string_lossy().to_string(),
                    destino: item.destino.to_string_lossy().to_string(),
                    nota: e.replace(';', ","),
                    tamano: None,
                    hash_md5: String::new(),
                };
                if let Err(ew) = escritor.registrar(&reg) {
                    error_fatal = Some(ew);
                    err_count += 1;
                    break;
                }
                err_count += 1;
            }
        }
    }

    if error_fatal.is_none() {
        for sc in &sin_clasificar {
            let reg = RegistroBitacora {
                fecha: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                accion: "SIN_CLASIFICAR".into(),
                origen: root.join(sc).to_string_lossy().to_string(),
                destino: String::new(),
                nota: "se quedo en su lugar".into(),
                tamano: None,
                hash_md5: String::new(),
            };
            if let Err(ew) = escritor.registrar(&reg) {
                error_fatal = Some(ew);
                err_count += 1;
                break;
            }
        }
    }

    ResumenEjecucion {
        simulacion: false,
        cambios: ok,
        errores: err_count,
        segundos: t0.elapsed().as_secs(),
        bitacora: Some(bpath),
        movimientos: mov_reales,
        conteo: vec![
            ("MOVER".into(), ok),
            ("SIN_CLASIFICAR".into(), sin_clasificar.len()),
        ],
        sin_clasificar,
        mensaje_error: error_fatal,
    }
}

fn ejecutar_reversion(
    root: &Path,
    opts: &OpcionesDocumentos,
    cfg: &ConfigDocumentos,
    t0: Instant,
    on_log: &dyn Fn(&str),
) -> ResumenEjecucion {
    let bdir = dir_bitacoras(root);
    let carpetas: Vec<PathBuf> = cfg.categorias.values().map(|cat| root.join(cat)).collect();
    ejecutar_reversion_desde_bitacora(
        &ParamsReversion {
            root,
            dir_bitacoras: &bdir,
            bitacora_a_revertir: opts.bitacora_a_revertir.as_ref(),
            sin_drive: opts.sin_drive,
            confirmar_sin_hash: opts.confirmar_sin_hash,
            acciones_revertibles: &["MOVER"],
            carpetas_a_podar: &carpetas,
            etiqueta: "Documentos",
            msg_sin_bitacora: "No hay ninguna bitácora pendiente por revertir.",
        },
        t0,
        on_log,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_documentos_proteccion_orden_y_reversion() {
        let root = std::env::temp_dir().join(format!("ord_test_docs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("Proyectos").join("MiApp")).unwrap();
        fs::write(root.join("Proyectos").join("MiApp").join("app.py"), b"x").unwrap();

        fs::write(root.join("Factura_Enero.xlsx"), b"fac").unwrap();
        fs::write(root.join("script_limpieza.ps1"), b"ps1").unwrap();
        fs::write(root.join("archivo_raro.xyz"), b"xyz").unwrap();
        fs::create_dir_all(root.join("Facturas")).unwrap();
        fs::write(root.join("Facturas").join("c1.pdf"), b"pdf").unwrap();

        let sim = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Simular,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert!(sim.mensaje_error.is_none());
        assert_eq!(sim.cambios, 3);
        assert_eq!(sim.sin_clasificar, vec!["archivo_raro.xyz"]);
        assert!(root.join("Factura_Enero.xlsx").exists());

        let real = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(real.cambios, 3);
        assert_eq!(real.errores, 0);
        assert!(root.join("Proyectos").join("MiApp").join("app.py").exists());
        assert!(root
            .join("05 Facturas y Finanzas")
            .join("Facturas")
            .join("c1.pdf")
            .exists());
        assert!(root
            .join("05 Facturas y Finanzas")
            .join("Factura_Enero.xlsx")
            .exists());
        assert!(root
            .join("06 Scripts y Codigo")
            .join("script_limpieza.ps1")
            .exists());
        assert!(root.join("archivo_raro.xyz").exists());

        let rev = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Revertir,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.cambios, 3);
        assert_eq!(rev.errores, 0);
        assert!(root.join("Factura_Enero.xlsx").exists());
        assert!(root.join("script_limpieza.ps1").exists());
        assert!(root.join("Facturas").join("c1.pdf").exists());
        assert!(!root.join("05 Facturas y Finanzas").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_documentos_plan_fijo_acentos_y_colision() {
        let root = std::env::temp_dir().join(format!("ord_test_docs2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let mut cfg = ConfigDocumentos::default();
        cfg.plan_fijo.insert(
            "Plantillas\u{00B4}s".into(),
            "01 Documentos y Textos".into(),
        );
        cfg.plan_fijo.insert(
            "utilidad-correo.js".into(),
            r"06 Scripts y Codigo\Utilidades\utilidad-correo.js".into(),
        );

        fs::create_dir_all(root.join("Plantillas\u{00B4}s")).unwrap();
        fs::write(root.join("Plantillas\u{00B4}s").join("doc1.pdf"), b"1").unwrap();
        fs::create_dir_all(root.join("06 Scripts y Codigo").join("Utilidades")).unwrap();
        fs::write(
            root.join("06 Scripts y Codigo")
                .join("Utilidades")
                .join("utilidad-correo.js"),
            b"old",
        )
        .unwrap();
        fs::write(root.join("utilidad-correo.js"), b"new").unwrap();

        let res = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: Some(cfg),
            },
            &|_| {},
        );
        assert_eq!(res.errores, 0);
        assert!(root
            .join("01 Documentos y Textos")
            .join("doc1.pdf")
            .exists());
        assert!(root
            .join("06 Scripts y Codigo")
            .join("Utilidades")
            .join("utilidad-correo_v2.js")
            .exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_documentos_reversion_parcial_no_marca_revertida_y_respeta_carpetas() {
        let root = std::env::temp_dir().join(format!("ord_test_docs_rev_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("script_a.ps1"), b"a").unwrap();
        fs::write(root.join("script_b.ps1"), b"b").unwrap();

        let ord = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(ord.cambios, 2);

        fs::write(root.join("script_b.ps1"), b"nuevo").unwrap();
        fs::create_dir_all(root.join("06 Scripts y Codigo").join("CarpetaUsuario")).unwrap();

        let rev = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Revertir,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.cambios, 1);
        assert_eq!(rev.errores, 1);
        let bit_name = rev
            .bitacora
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|s| s.to_str())
            .unwrap();
        assert!(!bit_name.ends_with("_REVERTIDA.csv"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_documentos_bitacora_no_escribible_detiene_antes_de_mover() {
        let root = std::env::temp_dir().join(format!("ord_test_docs_bit_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("Factura_1.xlsx"), b"fac").unwrap();
        // Bloquear `_Ordenar` poniendo un archivo en su lugar
        fs::write(root.join("_Ordenar"), b"bloqueo").unwrap();

        let res = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: None,
            },
            &|_| {},
        );
        assert!(res.mensaje_error.is_some());
        assert_eq!(res.cambios, 0);
        assert!(root.join("Factura_1.xlsx").exists());
        assert!(!root.join("05 Facturas y Finanzas").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_documentos_regex_invalida_avisa_y_no_organiza() {
        let root = std::env::temp_dir().join(format!("ord_test_docs_re_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        fs::write(root.join("Factura_1.xlsx"), b"fac").unwrap();

        let mut cfg = ConfigDocumentos::default();
        cfg.reglas_nombre.push(crate::core::config::ReglaRegex {
            patron: "[roto".into(),
            categoria: "FAC".into(),
        });

        let res = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                confirmar_sin_hash: false,
                config: Some(cfg),
            },
            &|_| {},
        );
        assert!(res.mensaje_error.is_some());
        assert_eq!(res.cambios, 0);
        assert!(root.join("Factura_1.xlsx").exists());

        let _ = fs::remove_dir_all(&root);
    }
}
