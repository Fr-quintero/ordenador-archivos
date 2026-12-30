use crate::core::common::nombre_libre;
use crate::sys;
use chrono::Local;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct RegistroBitacora {
    pub fecha: String,
    pub accion: String,
    pub origen: String,
    pub destino: String,
    pub nota: String,
}

#[derive(Debug, Clone)]
pub struct ArchivoBitacora {
    pub path: PathBuf,
    pub nombre: String,
    pub revertida: bool,
    pub modificada: Option<std::time::SystemTime>,
}

/// Genera una ruta de bitácora CSV que no sobrescribe corridas previas en el mismo segundo.
pub fn ruta_bitacora_unica(dir: &Path) -> PathBuf {
    let base = dir.join(format!("bitacora_{}.csv", Local::now().format("%Y%m%d_%H%M%S")));
    nombre_libre(&base).unwrap_or(base)
}

pub fn escribir_bitacora(path: &Path, registros: &[RegistroBitacora]) -> Result<(), String> {
    if let Some(padre) = path.parent() {
        fs::create_dir_all(sys::ruta_larga(padre))
            .map_err(|e| format!("No se pudo crear carpeta de bitácoras: {}", e))?;
    }
    let file = fs::File::create(sys::ruta_larga(path))
        .map_err(|e| format!("No se pudo crear bitácora '{}': {}", path.display(), e))?;
    let mut writer = csv::WriterBuilder::new()
        .delimiter(b';')
        .from_writer(file);
    for reg in registros {
        writer
            .serialize(reg)
            .map_err(|e| format!("Error escribiendo registro CSV: {}", e))?;
    }
    writer
        .flush()
        .map_err(|e| format!("Error cerrando CSV: {}", e))
}

pub fn leer_bitacora(path: &Path) -> Result<Vec<RegistroBitacora>, String> {
    let raw = fs::read_to_string(sys::ruta_larga(path))
        .map_err(|e| format!("No se pudo leer '{}': {}", path.display(), e))?;
    let clean = raw.trim_start_matches('\u{feff}');
    let mut reader = csv::ReaderBuilder::new()
        .delimiter(b';')
        .flexible(true)
        .from_reader(clean.as_bytes());
    let mut out = Vec::new();
    for res in reader.deserialize::<RegistroBitacora>() {
        match res {
            Ok(r) => out.push(r),
            Err(e) => return Err(format!("Error parseando CSV '{}': {}", path.display(), e)),
        }
    }
    Ok(out)
}

pub fn listar_bitacoras(dir: &Path) -> Vec<ArchivoBitacora> {
    let mut lista = Vec::new();
    let Ok(entries) = fs::read_dir(sys::ruta_larga(dir)) else {
        return lista;
    };
    for ent in entries.flatten() {
        let p = sys::sin_prefijo(&ent.path());
        let name = ent.file_name().to_string_lossy().to_string();
        if !name.starts_with("bitacora_") || !name.ends_with(".csv") {
            continue;
        }
        if let Ok(meta) = ent.metadata() {
            if meta.is_file() {
                lista.push(ArchivoBitacora {
                    revertida: name.ends_with("_REVERTIDA.csv"),
                    modificada: meta.modified().ok(),
                    path: p,
                    nombre: name,
                });
            }
        }
    }
    lista.sort_by(|a, b| b.nombre.cmp(&a.nombre));
    lista
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_roundtrip_bitacora_csv() {
        let dir = std::env::temp_dir().join(format!("ord_test_csv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let csv_path = dir.join("bitacora_20261215_100000.csv");

        let rows = vec![RegistroBitacora {
            fecha: "2026-12-15T10:00:00".into(),
            accion: "MOVER".into(),
            origen: r"C:\Users\demo\Documents\a.txt".into(),
            destino: r"C:\Users\demo\Documents\11 SISTEMAS Y SCRIPTS\a.txt".into(),
            nota: "ext:.txt".into(),
        }];

        escribir_bitacora(&csv_path, &rows).unwrap();
        let leidas = leer_bitacora(&csv_path).unwrap();
        assert_eq!(leidas, rows);

        let list = listar_bitacoras(&dir);
        assert_eq!(list.len(), 1);
        assert!(!list[0].revertida);

        let _ = fs::remove_dir_all(&dir);
    }
}
