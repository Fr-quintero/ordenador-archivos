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
    #[serde(default)]
    pub tamano: Option<u64>,
    #[serde(default)]
    pub hash_md5: String,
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
    let base = dir.join(format!(
        "bitacora_{}.csv",
        Local::now().format("%Y%m%d_%H%M%S")
    ));
    nombre_libre(&base).unwrap_or(base)
}

/// Escritor incremental de bitácora CSV con flush por operación.
pub struct EscritorBitacora {
    path: PathBuf,
    writer: csv::Writer<fs::File>,
    registros: usize,
}

impl EscritorBitacora {
    /// Crea la bitácora, escribe la cabecera y verifica que el archivo es escribible.
    pub fn crear(path: &Path) -> Result<Self, String> {
        if let Some(padre) = path.parent() {
            fs::create_dir_all(sys::ruta_larga(padre))
                .map_err(|e| format!("No se pudo crear carpeta de bitácoras: {}", e))?;
        }
        let file = fs::File::create(sys::ruta_larga(path))
            .map_err(|e| format!("No se pudo crear bitácora '{}': {}", path.display(), e))?;
        let mut writer = csv::WriterBuilder::new()
            .delimiter(b';')
            .has_headers(false)
            .from_writer(file);
        writer
            .write_record([
                "fecha", "accion", "origen", "destino", "nota", "tamano", "hash_md5",
            ])
            .map_err(|e| format!("No se pudo escribir cabecera CSV: {}", e))?;
        writer.flush().map_err(|e| {
            format!(
                "No se pudo inicializar bitácora '{}': {}",
                path.display(),
                e
            )
        })?;
        Ok(Self {
            path: path.to_path_buf(),
            writer,
            registros: 0,
        })
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn registrar(&mut self, reg: &RegistroBitacora) -> Result<(), String> {
        self.writer
            .serialize(reg)
            .map_err(|e| format!("Error escribiendo registro CSV: {}", e))?;
        self.writer.flush().map_err(|e| {
            format!(
                "Error haciendo flush de CSV '{}': {}",
                self.path.display(),
                e
            )
        })?;
        self.registros += 1;
        Ok(())
    }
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
            tamano: Some(12),
            hash_md5: "abc123".into(),
        }];

        let mut esc = EscritorBitacora::crear(&csv_path).unwrap();
        for r in &rows {
            esc.registrar(r).unwrap();
        }
        drop(esc);
        let leidas = leer_bitacora(&csv_path).unwrap();
        assert_eq!(leidas, rows);

        let list = listar_bitacoras(&dir);
        assert_eq!(list.len(), 1);
        assert!(!list[0].revertida);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_escritor_incremental_y_error_si_bloqueada() {
        let dir = std::env::temp_dir().join(format!("ord_test_inc_csv_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        // Bloqueo: la carpeta padre es un archivo
        let padre_archivo = dir.join("no_es_dir");
        fs::write(&padre_archivo, b"x").unwrap();
        assert!(EscritorBitacora::crear(&padre_archivo.join("bitacora.csv")).is_err());

        // Incremental flush verificable inmediatamente
        let csv_path = dir.join("bitacora_20261230_130000.csv");
        let mut esc = EscritorBitacora::crear(&csv_path).unwrap();
        esc.registrar(&RegistroBitacora {
            fecha: "2026-12-30T13:00:00".into(),
            accion: "clasificar".into(),
            origen: "a.pdf".into(),
            destino: r"01_Documentos\a.pdf".into(),
            nota: String::new(),
            tamano: Some(4),
            hash_md5: "deadbeef".into(),
        })
        .unwrap();
        // Leer mientras `esc` sigue abierto
        let leidas = leer_bitacora(&csv_path).unwrap();
        assert_eq!(leidas.len(), 1);
        assert_eq!(leidas[0].origen, "a.pdf");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_leer_bitacora_legacy_5_columnas() {
        let dir = std::env::temp_dir().join(format!("ord_test_csv_old_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let csv_path = dir.join("bitacora_20261215_090000.csv");
        fs::write(
            &csv_path,
            "fecha;accion;origen;destino;nota\n2026-12-15T09:00:00;MOVER;a.txt;01_Documentos\\a.txt;plan\n",
        )
        .unwrap();

        let filas = leer_bitacora(&csv_path).unwrap();
        assert_eq!(filas.len(), 1);
        assert_eq!(filas[0].tamano, None);
        assert!(filas[0].hash_md5.is_empty());

        let _ = fs::remove_dir_all(&dir);
    }
}
