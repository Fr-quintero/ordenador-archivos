use crate::core::bitacora::{leer_bitacora, listar_bitacoras, RegistroBitacora};
use crate::core::common::{
    canonicalizar_raiz, clave_ruta, confinar_en_raiz, md5_archivo_exacto, mover_seguro,
    validar_relativa_segura, MovimientoPlaneado, ResumenEjecucion,
};
use crate::core::drive::DriveGuard;
use crate::sys;
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Elimina solo carpetas realmente vacías de forma recursiva (sin `remove_dir_all` ni reparse points).
pub fn podar_vacias_seguro(dir: &Path) -> bool {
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

pub struct ParamsReversion<'a> {
    pub root: &'a Path,
    pub dir_bitacoras: &'a Path,
    pub bitacora_a_revertir: Option<&'a PathBuf>,
    pub sin_drive: bool,
    pub confirmar_sin_hash: bool,
    pub acciones_revertibles: &'a [&'a str],
    pub carpetas_a_podar: &'a [PathBuf],
    pub etiqueta: &'a str,
    pub msg_sin_bitacora: &'a str,
}

fn resolver_confinado(root_canon: &Path, raw: &str, campo: &str) -> Result<PathBuf, String> {
    let p = PathBuf::from(raw);
    let cand = if p.is_absolute() {
        p
    } else {
        validar_relativa_segura(raw, campo)?;
        root_canon.join(raw)
    };
    confinar_en_raiz(root_canon, &cand, campo)
}

fn error_reversion(t0: Instant, bitacora: Option<PathBuf>, msg: String) -> ResumenEjecucion {
    ResumenEjecucion {
        simulacion: false,
        cambios: 0,
        errores: 1,
        segundos: t0.elapsed().as_secs(),
        bitacora,
        movimientos: vec![],
        conteo: vec![],
        sin_clasificar: vec![],
        mensaje_error: Some(msg),
    }
}

/// Motor unificado de reversión para Descargas y Documentos con validación de confinamiento e identidad.
pub fn ejecutar_reversion_desde_bitacora(
    params: &ParamsReversion<'_>,
    t0: Instant,
    on_log: &dyn Fn(&str),
) -> ResumenEjecucion {
    let root_canon = match canonicalizar_raiz(params.root) {
        Ok(r) => r,
        Err(e) => return error_reversion(t0, None, e),
    };

    let bitacora = match params.bitacora_a_revertir {
        Some(p) => Some(p.clone()),
        None => listar_bitacoras(params.dir_bitacoras)
            .into_iter()
            .find(|b| !b.revertida)
            .map(|b| b.path),
    };

    let Some(bit_path) = bitacora else {
        return error_reversion(t0, None, params.msg_sin_bitacora.into());
    };

    let filas = match leer_bitacora(&bit_path) {
        Ok(f) => f,
        Err(e) => return error_reversion(t0, Some(bit_path), e),
    };

    let mut carpetas_podadas: HashSet<String> = HashSet::new();
    for f in &filas {
        if f.accion == "podar_carpeta_vacia" && !f.origen.is_empty() {
            if let Ok(p) =
                resolver_confinado(&root_canon, &f.origen, "bitacora.podar_carpeta_vacia")
            {
                carpetas_podadas.insert(clave_ruta(&p));
            }
        }
    }

    let mut mov_filas: Vec<RegistroBitacora> = filas
        .into_iter()
        .filter(|r| {
            params.acciones_revertibles.contains(&r.accion.as_str())
                && !r.origen.is_empty()
                && !r.destino.is_empty()
        })
        .collect();
    mov_filas.reverse();

    // Validar primero que TODAS las rutas origen/destino de la bitácora estén confinadas bajo root_canon.
    let mut plan_rutas: Vec<(PathBuf, PathBuf, &RegistroBitacora)> =
        Vec::with_capacity(mov_filas.len());
    let mut sin_hash: Vec<String> = Vec::new();
    for (idx, f) in mov_filas.iter().enumerate() {
        let src_act = match resolver_confinado(
            &root_canon,
            &f.destino,
            &format!("bitacora[{}].destino", idx),
        ) {
            Ok(p) => p,
            Err(e) => {
                on_log(&format!("ERROR: {}", e));
                return error_reversion(
                    t0,
                    Some(bit_path),
                    format!("Bitácora rechazada por ruta fuera de la raíz: {}", e),
                );
            }
        };
        let dst_orig = match resolver_confinado(
            &root_canon,
            &f.origen,
            &format!("bitacora[{}].origen", idx),
        ) {
            Ok(p) => p,
            Err(e) => {
                on_log(&format!("ERROR: {}", e));
                return error_reversion(
                    t0,
                    Some(bit_path),
                    format!("Bitácora rechazada por ruta fuera de la raíz: {}", e),
                );
            }
        };
        if f.tamano.is_none() && f.hash_md5.is_empty() {
            sin_hash.push(format!("{} -> {}", f.destino, f.origen));
        }
        plan_rutas.push((src_act, dst_orig, f));
    }

    if !sin_hash.is_empty() && !params.confirmar_sin_hash {
        let muestra = sin_hash
            .iter()
            .take(10)
            .cloned()
            .collect::<Vec<_>>()
            .join(" | ");
        let msg = format!(
            "Bitácora antigua sin hash de verificación ({} elementos: {}). Confirma expresamente la reversión antes de mover archivos.",
            sin_hash.len(),
            muestra
        );
        on_log(&msg);
        return error_reversion(t0, Some(bit_path), msg);
    }

    let _drive_guard = match DriveGuard::suspender_si_activo(!params.sin_drive, on_log) {
        Ok(g) => g,
        Err(err) => return error_reversion(t0, Some(bit_path), err),
    };

    on_log(&format!(
        "Revirtiendo {} movimientos de {} ({})...",
        plan_rutas.len(),
        params.etiqueta,
        bit_path.display()
    ));

    let mut movs = Vec::new();
    let mut ok = 0usize;
    let mut errs = 0usize;

    for (src_act, dst_orig, f) in &plan_rutas {
        if !sys::ruta_larga(src_act).exists() {
            if f.hash_md5 == "DIR" && carpetas_podadas.contains(&clave_ruta(src_act)) {
                if !sys::ruta_larga(dst_orig).exists() {
                    if let Err(e) = fs::create_dir_all(sys::ruta_larga(dst_orig)) {
                        on_log(&format!(
                            "ERROR recreando carpeta vacía '{}': {}",
                            dst_orig.display(),
                            e
                        ));
                        errs += 1;
                        continue;
                    }
                }
                movs.push(MovimientoPlaneado {
                    accion: "REVERTIR".into(),
                    origen: f.destino.clone(),
                    destino: f.origen.clone(),
                    nota: "carpeta restaurada tras poda".into(),
                });
                ok += 1;
                continue;
            }
            on_log(&format!("Falta destino (se omite): {}", src_act.display()));
            errs += 1;
            continue;
        }
        if sys::ruta_larga(dst_orig).exists() {
            on_log(&format!(
                "Ya existe origen (se omite): {}",
                dst_orig.display()
            ));
            errs += 1;
            continue;
        }

        // Verificar identidad si la bitácora registró tamaño y hash
        if let (Some(exp_len), false) = (f.tamano, f.hash_md5.is_empty()) {
            let is_dir = fs::symlink_metadata(sys::ruta_larga(src_act))
                .map(|m| m.is_dir())
                .unwrap_or(false);
            if is_dir {
                on_log(&format!(
                    "Identidad no coincide (esperaba archivo, hay carpeta): {}",
                    src_act.display()
                ));
                errs += 1;
                continue;
            }
            match md5_archivo_exacto(src_act) {
                Ok((act_len, act_hash)) => {
                    if act_len != exp_len || act_hash != f.hash_md5 {
                        on_log(&format!(
                            "Identidad no coincide (archivo modificado o sustituido, se omite): {}",
                            src_act.display()
                        ));
                        errs += 1;
                        continue;
                    }
                }
                Err(e) => {
                    on_log(&format!(
                        "No se pudo verificar identidad de '{}': {}",
                        src_act.display(),
                        e
                    ));
                    errs += 1;
                    continue;
                }
            }
        }

        match mover_seguro(src_act, dst_orig) {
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

    for p in params.carpetas_a_podar {
        if sys::ruta_larga(p).exists() {
            let _ = podar_vacias_seguro(p);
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
