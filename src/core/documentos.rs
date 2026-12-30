use crate::core::bitacora::{
    escribir_bitacora, leer_bitacora, listar_bitacoras, ruta_bitacora_unica, RegistroBitacora,
};
use crate::core::common::{
    clave_ruta, es_descarga_en_curso, mover_seguro, mutex_name_for_root,
    nombre_libre_con_ocupados, MovimientoPlaneado, ResumenEjecucion,
};
use crate::core::config::ConfigDocumentos;
use crate::core::drive::DriveGuard;
use crate::sys;
use chrono::Local;
use regex::Regex;
use std::collections::{HashMap, HashSet};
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

struct ItemPlan {
    origen: PathBuf,
    destino: PathBuf,
    motivo: String,
}

fn calcular_plan(root: &Path, cfg: &ConfigDocumentos) -> (Vec<ItemPlan>, Vec<String>) {
    let mut plan = Vec::new();
    let mut sin_clasificar = Vec::new();

    let plan_fijo: HashMap<String, String> = cfg
        .plan_fijo
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v.clone()))
        .collect();
    let reglas_nombre: Vec<(Regex, &str)> = cfg
        .reglas_nombre
        .iter()
        .filter_map(|r| Regex::new(&r.patron).ok().map(|re| (re, r.categoria.as_str())))
        .collect();
    let todas_categorias: Vec<&str> = cfg.categorias.values().map(String::as_str).collect();

    let Ok(entries) = fs::read_dir(sys::ruta_larga(root)) else {
        return (plan, sin_clasificar);
    };

    for ent in entries.flatten() {
        let full = sys::sin_prefijo(&ent.path());
        let name = ent.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();

        if cfg.no_tocar.iter().any(|n| n.eq_ignore_ascii_case(&name)) {
            continue;
        }
        if todas_categorias.iter().any(|c| c.eq_ignore_ascii_case(&name)) {
            continue;
        }
        if name.starts_with('_') || lower.starts_with("00 - ") || name.starts_with('.') {
            continue;
        }
        if sys::es_reparse_point(&full) {
            continue;
        }
        if name.starts_with("~$") {
            continue;
        }
        let is_dir = ent.metadata().map(|m| m.is_dir()).unwrap_or(false);
        if !is_dir && es_descarga_en_curso(&name) {
            continue;
        }

        let mut dest_rel: Option<String> = None;
        let mut motivo = String::new();

        if let Some(d) = plan_fijo.get(&lower) {
            dest_rel = Some(d.clone());
            motivo = "plan".into();
        } else {
            for (re, cod) in &reglas_nombre {
                if re.is_match(&name) {
                    if let Some(cat_dir) = cfg.categorias.get(*cod) {
                        dest_rel = Some(format!(r"{}\{}", cat_dir, name));
                        motivo = format!("nombre:{}", cod);
                        break;
                    }
                }
            }
            if dest_rel.is_none() && !is_dir {
                let mut ext = full
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{}", e.to_ascii_lowercase()))
                    .unwrap_or_default();
                if lower.ends_with(".tar.gz") {
                    ext = ".gz".into();
                }
                if let Some(cod) = cfg.reglas_ext.get(&ext) {
                    if let Some(cat_dir) = cfg.categorias.get(cod) {
                        dest_rel = Some(format!(r"{}\{}", cat_dir, name));
                        motivo = format!("ext:{}", ext);
                    }
                }
            }
        }

        if let Some(rel) = dest_rel {
            plan.push(ItemPlan {
                origen: full,
                destino: root.join(rel),
                motivo,
            });
        } else {
            sin_clasificar.push(name);
        }
    }

    let raices_cat: Vec<PathBuf> = todas_categorias.iter().map(|c| root.join(c)).collect();
    plan.sort_by(|a, b| {
        let a_top = if raices_cat.iter().any(|r| r == &a.destino) { 0 } else { 1 };
        let b_top = if raices_cat.iter().any(|r| r == &b.destino) { 0 } else { 1 };
        a_top.cmp(&b_top).then_with(|| a.destino.cmp(&b.destino))
    });
    sin_clasificar.sort();

    (plan, sin_clasificar)
}

pub fn obtener_estado_documentos_con_config(root: &Path, cfg: &ConfigDocumentos) -> EstadoDocumentos {
    let (plan, sin_clasificar) = calcular_plan(root, cfg);
    let bit_dir = dir_bitacoras(root);
    let bitacoras = listar_bitacoras(&bit_dir);
    let ultima_bitacora = bitacoras.first().map(|b| b.path.clone());
    let ultima_revertible = bitacoras
        .iter()
        .find(|b| !b.revertida)
        .map(|b| b.path.clone());

    EstadoDocumentos {
        pendientes_clasificar: plan.len(),
        sin_clasificar: sin_clasificar.len(),
        ultima_bitacora,
        ultima_revertible,
    }
}

#[allow(dead_code)]
pub fn obtener_estado_documentos(root: &Path) -> EstadoDocumentos {
    obtener_estado_documentos_con_config(root, &ConfigDocumentos::default())
}

/// Elimina solo carpetas realmente vacías de forma recursiva (sin `remove_dir_all` ni reparse points).
fn podar_vacias_seguro(dir: &Path) -> bool {
    if sys::es_reparse_point(dir) || !sys::ruta_larga(dir).exists() {
        return false;
    }
    let Ok(entries) = fs::read_dir(sys::ruta_larga(dir)) else {
        return false;
    };
    let mut vacia = true;
    for ent in entries.flatten() {
        let p = sys::sin_prefijo(&ent.path());
        if sys::es_reparse_point(&p) {
            vacia = false;
            continue;
        }
        let is_dir = ent.metadata().map(|m| m.is_dir()).unwrap_or(false);
        if is_dir {
            if !podar_vacias_seguro(&p) {
                vacia = false;
            }
        } else {
            vacia = false;
        }
    }
    if vacia {
        sys::quitar_solo_lectura(dir);
        fs::remove_dir(sys::ruta_larga(dir)).is_ok()
    } else {
        false
    }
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
    let (plan, sin_clasificar) = calcular_plan(&root, &cfg);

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

    let _drive_guard = match DriveGuard::suspender_si_activo(!opts.sin_drive, on_log) {
        Ok(g) => g,
        Err(err) => {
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

    let mut log_rows = Vec::new();
    let mut mov_reales = Vec::new();
    let mut ok = 0usize;
    let mut err_count = 0usize;

    let mut ocupados = HashSet::new();
    for item in &plan {
        let fecha = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let is_dir = fs::metadata(sys::ruta_larga(&item.origen))
            .map(|m| m.is_dir())
            .unwrap_or(false);
        if !is_dir && sys::esta_en_uso(&item.origen) {
            on_log(&format!("EN USO (se salta): {}", item.origen.display()));
            log_rows.push(RegistroBitacora {
                fecha,
                accion: "EN_USO".into(),
                origen: item.origen.to_string_lossy().to_string(),
                destino: String::new(),
                nota: "archivo abierto en otro programa".into(),
            });
            err_count += 1;
            continue;
        }

        let dest = match nombre_libre_con_ocupados(&item.destino, Some(&ocupados)) {
            Ok(d) => d,
            Err(e) => {
                on_log(&format!("ERROR: {}", e));
                log_rows.push(RegistroBitacora {
                    fecha,
                    accion: "ERROR".into(),
                    origen: item.origen.to_string_lossy().to_string(),
                    destino: item.destino.to_string_lossy().to_string(),
                    nota: e.replace(';', ","),
                });
                err_count += 1;
                continue;
            }
        };

        match mover_seguro(&item.origen, &dest) {
            Ok(()) => {
                ocupados.insert(clave_ruta(&dest));
                let mut nota = item.motivo.clone();
                if dest != item.destino {
                    nota.push_str(";renombrado_por_colision");
                }
                let orig_s = item.origen.to_string_lossy().to_string();
                let dest_s = dest.to_string_lossy().to_string();
                log_rows.push(RegistroBitacora {
                    fecha,
                    accion: "MOVER".into(),
                    origen: orig_s,
                    destino: dest_s,
                    nota: nota.clone(),
                });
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
                log_rows.push(RegistroBitacora {
                    fecha,
                    accion: "ERROR".into(),
                    origen: item.origen.to_string_lossy().to_string(),
                    destino: item.destino.to_string_lossy().to_string(),
                    nota: e.replace(';', ","),
                });
                err_count += 1;
            }
        }
    }

    for sc in &sin_clasificar {
        log_rows.push(RegistroBitacora {
            fecha: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
            accion: "SIN_CLASIFICAR".into(),
            origen: root.join(sc).to_string_lossy().to_string(),
            destino: String::new(),
            nota: "se quedo en su lugar".into(),
        });
    }

    let bdir = dir_bitacoras(&root);
    let bpath = ruta_bitacora_unica(&bdir);
    let bitacora_guardada = if escribir_bitacora(&bpath, &log_rows).is_ok() {
        Some(bpath)
    } else {
        None
    };

    ResumenEjecucion {
        simulacion: false,
        cambios: ok,
        errores: err_count,
        segundos: t0.elapsed().as_secs(),
        bitacora: bitacora_guardada,
        movimientos: mov_reales,
        conteo: vec![
            ("MOVER".into(), ok),
            ("SIN_CLASIFICAR".into(), sin_clasificar.len()),
        ],
        sin_clasificar,
        mensaje_error: None,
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
    let bitacora = match &opts.bitacora_a_revertir {
        Some(p) => Some(p.clone()),
        None => listar_bitacoras(&bdir)
            .into_iter()
            .find(|b| !b.revertida)
            .map(|b| b.path),
    };

    let Some(bit_path) = bitacora else {
        return ResumenEjecucion {
            simulacion: false,
            cambios: 0,
            errores: 1,
            segundos: t0.elapsed().as_secs(),
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some("No hay ninguna bitácora pendiente por revertir.".into()),
        };
    };

    let filas = match leer_bitacora(&bit_path) {
        Ok(f) => f,
        Err(e) => {
            return ResumenEjecucion {
                simulacion: false,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: Some(bit_path),
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar: vec![],
                mensaje_error: Some(e),
            };
        }
    };

    let mut mover_filas: Vec<RegistroBitacora> =
        filas.into_iter().filter(|r| r.accion == "MOVER").collect();
    mover_filas.reverse();

    let _drive_guard = match DriveGuard::suspender_si_activo(!opts.sin_drive, on_log) {
        Ok(g) => g,
        Err(err) => {
            return ResumenEjecucion {
                simulacion: false,
                cambios: 0,
                errores: 1,
                segundos: t0.elapsed().as_secs(),
                bitacora: Some(bit_path),
                movimientos: vec![],
                conteo: vec![],
                sin_clasificar: vec![],
                mensaje_error: Some(err),
            };
        }
    };

    on_log(&format!(
        "Revirtiendo {} movimientos de {}...",
        mover_filas.len(),
        bit_path.display()
    ));

    let mut movs = Vec::new();
    let mut ok = 0usize;
    let mut errs = 0usize;

    for f in &mover_filas {
        let src_act = PathBuf::from(&f.destino);
        let dst_orig = PathBuf::from(&f.origen);
        if !sys::ruta_larga(&src_act).exists() {
            on_log(&format!("Falta destino (se omite): {}", src_act.display()));
            errs += 1;
            continue;
        }
        if sys::ruta_larga(&dst_orig).exists() {
            on_log(&format!("Ya existe origen (se omite): {}", dst_orig.display()));
            errs += 1;
            continue;
        }
        match mover_seguro(&src_act, &dst_orig) {
            Ok(()) => {
                movs.push(MovimientoPlaneado {
                    accion: "REVERTIR".into(),
                    origen: f.destino.clone(),
                    destino: f.origen.clone(),
                    nota: "restaurado".into(),
                });
                ok += 1;
            }
            Err(e) => {
                on_log(&format!("ERROR revirtiendo: {}", e));
                errs += 1;
            }
        }
    }

    for cat in cfg.categorias.values() {
        let p = root.join(cat);
        if sys::ruta_larga(&p).exists() {
            let _ = podar_vacias_seguro(&p);
        }
    }

    let mut bit_final = bit_path.clone();
    if errs == 0 {
        if let Some(name) = bit_path.file_name().and_then(|s| s.to_str()) {
            if !name.ends_with("_REVERTIDA.csv") {
                let nuevo_nombre = name.replace(".csv", "_REVERTIDA.csv");
                let nuevo_path = bit_path.with_file_name(nuevo_nombre);
                if fs::rename(sys::ruta_larga(&bit_path), sys::ruta_larga(&nuevo_path)).is_ok() {
                    bit_final = nuevo_path;
                }
            }
        }
    } else {
        on_log(&format!(
            "Reversión parcial ({} errores); la bitácora no se marcó como revertida para permitir reintentos.",
            errs
        ));
    }

    ResumenEjecucion {
        simulacion: false,
        cambios: ok,
        errores: errs,
        segundos: t0.elapsed().as_secs(),
        bitacora: Some(bit_final),
        movimientos: movs,
        conteo: vec![("REVERTIR".into(), ok)],
        sin_clasificar: vec![],
        mensaje_error: None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_documentos_proteccion_orden_y_reversion() {
        let root = std::env::temp_dir().join(format!("ord_test_docs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("01 PROYECTOS").join("GI-NAOS")).unwrap();
        fs::write(root.join("01 PROYECTOS").join("GI-NAOS").join("app.py"), b"x").unwrap();

        fs::write(root.join("Cotizacion_Acero.xlsx"), b"cot").unwrap();
        fs::write(root.join("script_limpieza.ps1"), b"ps1").unwrap();
        fs::write(root.join("archivo_raro.xyz"), b"xyz").unwrap();
        fs::create_dir_all(root.join("Cotizaciones")).unwrap();
        fs::write(root.join("Cotizaciones").join("c1.pdf"), b"pdf").unwrap();

        // Simular
        let sim = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Simular,
                sin_drive: true,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert!(sim.mensaje_error.is_none());
        assert_eq!(sim.cambios, 3);
        assert_eq!(sim.sin_clasificar, vec!["archivo_raro.xyz"]);
        assert!(root.join("Cotizacion_Acero.xlsx").exists());

        // Ordenar real
        let real = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(real.cambios, 3);
        assert_eq!(real.errores, 0);
        assert!(root.join("01 PROYECTOS").join("GI-NAOS").join("app.py").exists());
        assert!(root.join("02 COTIZACIONES").join("c1.pdf").exists());
        assert!(root.join("02 COTIZACIONES").join("Cotizacion_Acero.xlsx").exists());
        assert!(root.join("11 SISTEMAS Y SCRIPTS").join("script_limpieza.ps1").exists());
        assert!(root.join("archivo_raro.xyz").exists());

        // Revertir
        let rev = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Revertir,
                sin_drive: true,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.cambios, 3);
        assert_eq!(rev.errores, 0);
        assert!(root.join("Cotizacion_Acero.xlsx").exists());
        assert!(root.join("script_limpieza.ps1").exists());
        assert!(root.join("Cotizaciones").join("c1.pdf").exists());
        assert!(!root.join("02 COTIZACIONES").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_documentos_plan_fijo_acentos_y_colision() {
        let root = std::env::temp_dir().join(format!("ord_test_docs2_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join("PTE\u{00B4}s")).unwrap();
        fs::write(root.join("PTE\u{00B4}s").join("doc1.pdf"), b"1").unwrap();
        fs::create_dir_all(root.join("11 SISTEMAS Y SCRIPTS").join("Scripts Outlook")).unwrap();
        fs::write(
            root.join("11 SISTEMAS Y SCRIPTS")
                .join("Scripts Outlook")
                .join("reglas-outlook.js"),
            b"old",
        )
        .unwrap();
        fs::write(root.join("reglas-outlook.js"), b"new").unwrap();

        let res = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Ordenar,
                sin_drive: true,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(res.errores, 0);
        assert!(root.join("07 PTE").join("doc1.pdf").exists());
        assert!(root
            .join("11 SISTEMAS Y SCRIPTS")
            .join("Scripts Outlook")
            .join("reglas-outlook_v2.js")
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
                config: None,
            },
            &|_| {},
        );
        assert_eq!(ord.cambios, 2);

        // Simulamos un conflicto en el origen de script_b.ps1 y una subcarpeta vacía del usuario en categoría
        fs::write(root.join("script_b.ps1"), b"nuevo").unwrap();
        fs::create_dir_all(root.join("11 SISTEMAS Y SCRIPTS").join("CarpetaUsuario")).unwrap();

        let rev = ejecutar_documentos(
            &OpcionesDocumentos {
                root: root.clone(),
                modo: ModoDocumentos::Revertir,
                sin_drive: true,
                bitacora_a_revertir: None,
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
}
