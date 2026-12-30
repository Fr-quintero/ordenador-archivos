use crate::sys;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct EstadoJson {
    pub fecha: String,
    pub tipo: String,
    pub origen: String,
    pub cambios: usize,
    pub errores: usize,
    pub bitacora: Option<String>,
}

#[derive(Debug, Clone)]
pub struct MovimientoPlaneado {
    pub accion: String,
    pub origen: String,
    pub destino: String,
    pub nota: String,
}

#[derive(Debug, Clone)]
pub struct ResumenEjecucion {
    pub simulacion: bool,
    pub cambios: usize,
    pub errores: usize,
    pub segundos: u64,
    pub bitacora: Option<PathBuf>,
    pub movimientos: Vec<MovimientoPlaneado>,
    pub conteo: Vec<(String, usize)>,
    pub sin_clasificar: Vec<String>,
    pub mensaje_error: Option<String>,
}

/// Clave normalizada para comparar rutas sin distinguir mayúsculas/minúsculas en Windows.
pub fn clave_ruta(p: &Path) -> String {
    sys::normalizar_raiz(p).to_string_lossy().to_lowercase()
}

fn esta_ocupado(destino: &Path, ocupados: Option<&HashSet<String>>) -> bool {
    if sys::ruta_larga(destino).exists() {
        return true;
    }
    ocupados.is_some_and(|set| set.contains(&clave_ruta(destino)))
}

/// Busca un nombre de destino libre agregando `_v2`, `_v3`, ... si ya existe en disco o en `ocupados`.
pub fn nombre_libre_con_ocupados(
    destino: &Path,
    ocupados: Option<&HashSet<String>>,
) -> Result<PathBuf, String> {
    if !esta_ocupado(destino, ocupados) {
        return Ok(destino.to_path_buf());
    }
    let padre = destino
        .parent()
        .ok_or_else(|| format!("Ruta sin carpeta padre: {}", destino.display()))?;
    let stem = destino
        .file_stem()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("Nombre inválido: {}", destino.display()))?;
    let ext = destino
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e))
        .unwrap_or_default();

    for n in 2..500 {
        let cand = padre.join(format!("{}_v{}{}", stem, n, ext));
        if !esta_ocupado(&cand, ocupados) {
            return Ok(cand);
        }
    }
    Err(format!("Sin nombre libre disponible para {}", destino.display()))
}

/// Busca un nombre de destino libre agregando `_v2`, `_v3`, ... si ya existe.
pub fn nombre_libre(destino: &Path) -> Result<PathBuf, String> {
    nombre_libre_con_ocupados(destino, None)
}

fn copiar_dir_recursivo(src: &Path, dst: &Path) -> std::io::Result<()> {
    fs::create_dir_all(sys::ruta_larga(dst))?;
    for ent in fs::read_dir(sys::ruta_larga(src))? {
        let ent = ent?;
        let src_item = sys::sin_prefijo(&ent.path());
        if sys::es_reparse_point(&src_item) {
            continue;
        }
        let dst_item = dst.join(ent.file_name());
        if ent.metadata()?.is_dir() {
            copiar_dir_recursivo(&src_item, &dst_item)?;
        } else {
            fs::copy(sys::ruta_larga(&src_item), sys::ruta_larga(&dst_item))?;
        }
    }
    Ok(())
}

/// Mueve un archivo o carpeta creando el directorio destino si hace falta.
/// Si el origen y destino están en volúmenes distintos (`ERROR_NOT_SAME_DEVICE`), copia y elimina.
pub fn mover_seguro(origen: &Path, destino: &Path) -> Result<(), String> {
    if let Some(padre) = destino.parent() {
        fs::create_dir_all(sys::ruta_larga(padre))
            .map_err(|e| format!("No se pudo crear carpeta '{}': {}", padre.display(), e))?;
    }
    let src_l = sys::ruta_larga(origen);
    let dst_l = sys::ruta_larga(destino);
    match fs::rename(&src_l, &dst_l) {
        Ok(()) => Ok(()),
        Err(e) if matches!(e.raw_os_error(), Some(17) | Some(18)) => {
            let meta = fs::metadata(&src_l).map_err(|me| {
                format!("Error leyendo '{}' para mover entre volúmenes: {}", origen.display(), me)
            })?;
            if meta.is_dir() {
                copiar_dir_recursivo(origen, destino).map_err(|ce| {
                    format!(
                        "Error copiando carpeta '{}' -> '{}': {}",
                        origen.display(),
                        destino.display(),
                        ce
                    )
                })?;
                fs::remove_dir_all(&src_l).map_err(|re| {
                    format!(
                        "Copiado pero no se pudo borrar carpeta origen '{}': {}",
                        origen.display(),
                        re
                    )
                })?;
            } else {
                fs::copy(&src_l, &dst_l).map_err(|ce| {
                    format!(
                        "Error copiando '{}' -> '{}': {}",
                        origen.display(),
                        destino.display(),
                        ce
                    )
                })?;
                sys::quitar_solo_lectura(origen);
                fs::remove_file(&src_l).map_err(|re| {
                    let _ = fs::remove_file(&dst_l);
                    format!(
                        "Error moviendo '{}' -> '{}': {}",
                        origen.display(),
                        destino.display(),
                        re
                    )
                })?;
            }
            Ok(())
        }
        Err(e) => Err(format!(
            "Error moviendo '{}' -> '{}': {}",
            origen.display(),
            destino.display(),
            e
        )),
    }
}

pub fn es_descarga_en_curso(nombre: &str) -> bool {
    let lower = nombre.to_ascii_lowercase();
    [
        ".crdownload",
        ".part",
        ".partial",
        ".opdownload",
        ".download",
        ".tmp",
    ]
    .iter()
    .any(|ext| lower.ends_with(ext))
}

pub fn leer_estado_json(path: &Path) -> Option<EstadoJson> {
    let raw = fs::read_to_string(sys::ruta_larga(path)).ok()?;
    let clean = raw.trim_start_matches('\u{feff}');
    serde_json::from_str::<EstadoJson>(clean).ok()
}

pub fn guardar_estado_json(path: &Path, estado: &EstadoJson) -> Result<(), String> {
    if let Some(padre) = path.parent() {
        fs::create_dir_all(sys::ruta_larga(padre))
            .map_err(|e| format!("No se pudo crear carpeta de estado: {}", e))?;
    }
    let json = serde_json::to_string_pretty(estado)
        .map_err(|e| format!("Error serializando estado.json: {}", e))?;
    fs::write(sys::ruta_larga(path), json)
        .map_err(|e| format!("Error guardando estado.json: {}", e))
}

/// Genera un nombre de mutex único por carpeta raíz (FNV-1a 64-bit) para proteger esa ruta.
pub fn mutex_name_for_root(prefijo: &str, root: &Path) -> String {
    let s = sys::normalizar_raiz(root).to_string_lossy().to_lowercase();
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in s.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!(r"Local\{}_{:016x}", prefijo, hash)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_nombre_libre_colisiones() {
        let dir = std::env::temp_dir().join(format!("ord_test_free_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let base = dir.join("archivo.txt");
        assert_eq!(nombre_libre(&base).unwrap(), base);

        fs::write(&base, "1").unwrap();
        let v2 = dir.join("archivo_v2.txt");
        assert_eq!(nombre_libre(&base).unwrap(), v2);

        fs::write(&v2, "2").unwrap();
        let v3 = dir.join("archivo_v3.txt");
        assert_eq!(nombre_libre(&base).unwrap(), v3);

        let mut ocupados = HashSet::new();
        ocupados.insert(clave_ruta(&v3));
        let v4 = dir.join("archivo_v4.txt");
        assert_eq!(nombre_libre_con_ocupados(&base, Some(&ocupados)).unwrap(), v4);

        let _ = fs::remove_dir_all(&dir);
    }
}
