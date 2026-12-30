use crate::core::bitacora::{leer_bitacora, listar_bitacoras, RegistroBitacora};
use crate::core::common::{mover_seguro, MovimientoPlaneado, ResumenEjecucion};
use crate::core::drive::DriveGuard;
use crate::sys;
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
    pub acciones_revertibles: &'a [&'a str],
    pub carpetas_a_podar: &'a [PathBuf],
    pub etiqueta: &'a str,
    pub msg_sin_bitacora: &'a str,
}

/// Motor unificado de reversión para Descargas y Documentos.
pub fn ejecutar_reversion_desde_bitacora(
    params: &ParamsReversion<'_>,
    t0: Instant,
    on_log: &dyn Fn(&str),
) -> ResumenEjecucion {
    let bitacora = match params.bitacora_a_revertir {
        Some(p) => Some(p.clone()),
        None => listar_bitacoras(params.dir_bitacoras)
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
            mensaje_error: Some(params.msg_sin_bitacora.into()),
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

    let mut mov_filas: Vec<RegistroBitacora> = filas
        .into_iter()
        .filter(|r| {
            params.acciones_revertibles.contains(&r.accion.as_str())
                && !r.origen.is_empty()
                && !r.destino.is_empty()
        })
        .collect();
    mov_filas.reverse();

    let _drive_guard = match DriveGuard::suspender_si_activo(!params.sin_drive, on_log) {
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
        "Revirtiendo {} movimientos de {} ({})...",
        mov_filas.len(),
        params.etiqueta,
        bit_path.display()
    ));

    let mut movs = Vec::new();
    let mut ok = 0usize;
    let mut errs = 0usize;

    for f in &mov_filas {
        let p_dst = PathBuf::from(&f.destino);
        let p_ori = PathBuf::from(&f.origen);
        let src_act = if p_dst.is_absolute() {
            p_dst
        } else {
            params.root.join(&f.destino)
        };
        let dst_orig = if p_ori.is_absolute() {
            p_ori
        } else {
            params.root.join(&f.origen)
        };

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
