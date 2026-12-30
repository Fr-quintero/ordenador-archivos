use crate::sys;
use md5::{Digest, Md5};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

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

/// Verifica que una ruta relativa de configuración o bitácora no sea absoluta ni contenga `..`.
pub fn validar_relativa_segura(rel: &str, contexto: &str) -> Result<PathBuf, String> {
    let trimmed = rel.trim();
    if trimmed.is_empty() || trimmed == "." {
        return Err(format!("Ruta vacía o inválida en {}", contexto));
    }
    if trimmed.starts_with('\\') || trimmed.starts_with('/') {
        return Err(format!(
            "Ruta fuera de la raíz (no puede iniciar con barra) en {}: '{}'",
            contexto, rel
        ));
    }
    let p = Path::new(trimmed);
    if p.is_absolute() {
        return Err(format!(
            "Ruta absoluta rechazada en {}: '{}'",
            contexto, rel
        ));
    }
    for comp in p.components() {
        match comp {
            Component::Prefix(_) | Component::RootDir => {
                return Err(format!(
                    "Ruta con prefijo o raíz rechazada en {}: '{}'",
                    contexto, rel
                ));
            }
            Component::ParentDir => {
                return Err(format!(
                    "Ruta con '..' rechazada en {}: '{}'",
                    contexto, rel
                ));
            }
            Component::CurDir | Component::Normal(_) => {}
        }
    }
    Ok(p.to_path_buf())
}

fn componentes_norm(p: &Path) -> Vec<String> {
    sys::normalizar_raiz(p)
        .components()
        .map(|c| c.as_os_str().to_string_lossy().to_lowercase())
        .collect()
}

pub fn ruta_es_bajo_raiz(root_canon: &Path, candidate_canon: &Path) -> bool {
    let rc = componentes_norm(root_canon);
    let cc = componentes_norm(candidate_canon);
    !rc.is_empty() && cc.len() >= rc.len() && cc[..rc.len()] == rc[..]
}

/// Canonicaliza la carpeta raíz comprobando que existe y no es un archivo.
pub fn canonicalizar_raiz(root: &Path) -> Result<PathBuf, String> {
    let canon = fs::canonicalize(sys::ruta_larga(root)).map_err(|e| {
        format!(
            "No se pudo resolver la carpeta raíz '{}': {}",
            root.display(),
            e
        )
    })?;
    Ok(sys::sin_prefijo(&canon))
}

/// Verifica que `target` (ya sea existente o por crear) quede estrictamente bajo `root_canon`
/// y que ningún ancestro intermedio sea un enlace/reparse point que escape de la raíz.
pub fn confinar_en_raiz(
    root_canon: &Path,
    target: &Path,
    contexto: &str,
) -> Result<PathBuf, String> {
    for comp in target.components() {
        if matches!(comp, Component::ParentDir) {
            return Err(format!(
                "Ruta con '..' rechazada en {}: '{}'",
                contexto,
                target.display()
            ));
        }
    }

    // Buscar el ancestro existente más profundo y comprobar ausencia de reparse points en la cadena.
    let mut cur = Some(target);
    let mut cola: Vec<std::ffi::OsString> = Vec::new();
    let mut ancestro_existente: Option<PathBuf> = None;

    while let Some(p) = cur {
        let lp = sys::ruta_larga(p);
        if lp.exists() {
            if sys::es_reparse_point(p) {
                return Err(format!(
                    "Ruta rechazada en {}: '{}' apunta a un enlace o reparse point.",
                    contexto,
                    p.display()
                ));
            }
            ancestro_existente = Some(p.to_path_buf());
            break;
        }
        if let Some(name) = p.file_name() {
            cola.push(name.to_os_string());
        }
        cur = p.parent();
    }

    let Some(anc) = ancestro_existente else {
        return Err(format!(
            "Ruta sin ancestro existente bajo raíz en {}: '{}'",
            contexto,
            target.display()
        ));
    };

    // Comprobar que ningún ancestro desde `anc` hasta `root_canon` sea reparse point.
    let anc_canon = fs::canonicalize(sys::ruta_larga(&anc)).map_err(|e| {
        format!(
            "No se pudo canonicalizar '{}' en {}: {}",
            anc.display(),
            contexto,
            e
        )
    })?;
    let anc_clean = sys::sin_prefijo(&anc_canon);
    if !ruta_es_bajo_raiz(root_canon, &anc_clean) {
        return Err(format!(
            "Ruta fuera de la raíz permitida en {}: '{}' resuelve a '{}' (fuera de '{}')",
            contexto,
            target.display(),
            anc_clean.display(),
            root_canon.display()
        ));
    }

    // También comprobar ancestros intermedios entre root y anc por si hubiera un reparse point interno.
    let mut check = anc.as_path();
    let root_depth = componentes_norm(root_canon).len();
    while componentes_norm(check).len() > root_depth {
        if let Ok(c_can) = fs::canonicalize(sys::ruta_larga(check)) {
            if clave_ruta(&sys::sin_prefijo(&c_can)) == clave_ruta(root_canon) {
                break;
            }
        }
        if sys::es_reparse_point(check) {
            return Err(format!(
                "Ruta rechazada en {}: '{}' atraviesa un enlace o reparse point.",
                contexto,
                target.display()
            ));
        }
        match check.parent() {
            Some(par) => check = par,
            None => break,
        }
    }

    let mut out = anc_clean;
    for comp in cola.into_iter().rev() {
        out.push(comp);
    }
    Ok(out)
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
    Err(format!(
        "Sin nombre libre disponible para {}",
        destino.display()
    ))
}

/// Busca un nombre de destino libre agregando `_v2`, `_v3`, ... si ya existe.
pub fn nombre_libre(destino: &Path) -> Result<PathBuf, String> {
    nombre_libre_con_ocupados(destino, None)
}

enum ErrorMover {
    DestinoYaExiste(String),
    Otro(String),
}

fn es_error_destino_existe(e: &io::Error) -> bool {
    e.kind() == io::ErrorKind::AlreadyExists || matches!(e.raw_os_error(), Some(80) | Some(183))
}

fn crear_archivo_temporal(dir: &Path) -> Result<(PathBuf, fs::File), String> {
    let pid = std::process::id();
    for _ in 0..100 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let cand = dir.join(format!(".ord_tmp_{}_{}", pid, seq));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(sys::ruta_larga(&cand))
        {
            Ok(f) => return Ok((cand, f)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "No se pudo crear archivo temporal en '{}': {}",
                    dir.display(),
                    e
                ))
            }
        }
    }
    Err(format!(
        "No se encontró nombre temporal libre en '{}'",
        dir.display()
    ))
}

fn crear_dir_temporal(dir: &Path) -> Result<PathBuf, String> {
    let pid = std::process::id();
    for _ in 0..100 {
        let seq = TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let cand = dir.join(format!(".ord_tmpdir_{}_{}", pid, seq));
        match fs::create_dir(sys::ruta_larga(&cand)) {
            Ok(()) => return Ok(cand),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "No se pudo crear carpeta temporal en '{}': {}",
                    dir.display(),
                    e
                ))
            }
        }
    }
    Err(format!(
        "No se encontró carpeta temporal libre en '{}'",
        dir.display()
    ))
}

pub fn md5_archivo_exacto(path: &Path) -> Result<(u64, String), String> {
    let mut file = fs::File::open(sys::ruta_larga(path))
        .map_err(|e| format!("Error abriendo '{}' para verificar: {}", path.display(), e))?;
    let mut hasher = Md5::new();
    let mut buf = [0u8; 65536];
    let mut total = 0u64;
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Error leyendo '{}' para verificar: {}", path.display(), e))?;
        if n == 0 {
            break;
        }
        total += n as u64;
        hasher.update(&buf[..n]);
    }
    Ok((total, format!("{:x}", hasher.finalize())))
}

fn copiar_y_verificar_archivo(
    src: &Path,
    dst_parent: &Path,
    fallo_en_bytes: Option<u64>,
) -> Result<PathBuf, String> {
    let src_l = sys::ruta_larga(src);
    let mut src_file = fs::File::open(&src_l)
        .map_err(|e| format!("No se pudo abrir '{}' para copiar: {}", src.display(), e))?;
    let src_len = src_file
        .metadata()
        .map_err(|e| format!("No se pudo leer tamaño de '{}': {}", src.display(), e))?
        .len();

    let (tmp_path, mut tmp_file) = crear_archivo_temporal(dst_parent)?;
    let mut hasher = Md5::new();
    let mut buf = [0u8; 65536];
    let mut copiados = 0u64;

    let res_copia: Result<(), String> = (|| {
        loop {
            let n = src_file
                .read(&mut buf)
                .map_err(|e| format!("Error leyendo '{}': {}", src.display(), e))?;
            if n == 0 {
                break;
            }
            if let Some(lim) = fallo_en_bytes {
                if copiados + (n as u64) > lim {
                    return Err("Error simulado a mitad de copia".into());
                }
            }
            tmp_file.write_all(&buf[..n]).map_err(|e| {
                format!("Error escribiendo temporal '{}': {}", tmp_path.display(), e)
            })?;
            hasher.update(&buf[..n]);
            copiados += n as u64;
        }
        tmp_file
            .flush()
            .and_then(|_| tmp_file.sync_all())
            .map_err(|e| {
                format!(
                    "Error sincronizando temporal '{}': {}",
                    tmp_path.display(),
                    e
                )
            })?;
        Ok(())
    })();

    drop(tmp_file);
    drop(src_file);

    if let Err(e) = res_copia {
        let _ = fs::remove_file(sys::ruta_larga(&tmp_path));
        return Err(e);
    }

    let hash_origen = format!("{:x}", hasher.finalize());
    let (tmp_len, hash_tmp) = match md5_archivo_exacto(&tmp_path) {
        Ok(v) => v,
        Err(e) => {
            let _ = fs::remove_file(sys::ruta_larga(&tmp_path));
            return Err(e);
        }
    };

    if copiados != src_len || tmp_len != src_len || hash_tmp != hash_origen {
        let _ = fs::remove_file(sys::ruta_larga(&tmp_path));
        return Err(format!(
            "Verificación falló copiando '{}' (tamaño o hash distinto); origen intacto.",
            src.display()
        ));
    }

    Ok(tmp_path)
}

fn contiene_reparse_point(dir: &Path) -> Result<Option<PathBuf>, String> {
    if sys::es_reparse_point(dir) {
        return Ok(Some(dir.to_path_buf()));
    }
    let mut stack = vec![dir.to_path_buf()];
    while let Some(cur) = stack.pop() {
        let entries = fs::read_dir(sys::ruta_larga(&cur)).map_err(|e| {
            format!(
                "No se pudo inspeccionar '{}' buscando enlaces: {}",
                cur.display(),
                e
            )
        })?;
        for ent in entries {
            let ent = ent.map_err(|e| format!("Error listando '{}': {}", cur.display(), e))?;
            let p = sys::sin_prefijo(&ent.path());
            if sys::es_reparse_point(&p) {
                return Ok(Some(p));
            }
            let meta = ent
                .metadata()
                .map_err(|e| format!("No se pudo leer metadata de '{}': {}", p.display(), e))?;
            if meta.is_dir() {
                stack.push(p);
            }
        }
    }
    Ok(None)
}

fn copiar_dir_verificado(
    src: &Path,
    tmp_root: &Path,
    fallo_en_bytes: Option<u64>,
) -> Result<(), String> {
    let mut stack = vec![(src.to_path_buf(), tmp_root.to_path_buf())];
    while let Some((cur_src, cur_dst)) = stack.pop() {
        let entries = fs::read_dir(sys::ruta_larga(&cur_src)).map_err(|e| {
            format!(
                "No se pudo leer carpeta '{}' durante copia: {}",
                cur_src.display(),
                e
            )
        })?;
        for ent in entries {
            let ent = ent.map_err(|e| format!("Error leyendo entrada: {}", e))?;
            let src_item = sys::sin_prefijo(&ent.path());
            if sys::es_reparse_point(&src_item) {
                return Err(format!(
                    "Se detectó enlace o reparse point en '{}'; copia abortada.",
                    src_item.display()
                ));
            }
            let dst_item = cur_dst.join(ent.file_name());
            let meta = ent.metadata().map_err(|e| {
                format!(
                    "No se pudo leer metadata de '{}': {}",
                    src_item.display(),
                    e
                )
            })?;
            if meta.is_dir() {
                fs::create_dir(sys::ruta_larga(&dst_item)).map_err(|e| {
                    format!(
                        "No se pudo crear subcarpeta '{}': {}",
                        dst_item.display(),
                        e
                    )
                })?;
                stack.push((src_item, dst_item));
            } else {
                let tmp_f = copiar_y_verificar_archivo(&src_item, &cur_dst, fallo_en_bytes)?;
                if let Err(e) = sys::rename_sin_sobrescribir(&tmp_f, &dst_item) {
                    let _ = fs::remove_file(sys::ruta_larga(&tmp_f));
                    return Err(format!(
                        "No se pudo finalizar archivo '{}': {}",
                        dst_item.display(),
                        e
                    ));
                }
            }
        }
    }
    Ok(())
}

fn mover_seguro_interno(
    origen: &Path,
    destino: &Path,
    forzar_copia: bool,
    fallo_en_bytes: Option<u64>,
) -> Result<(), ErrorMover> {
    if sys::ruta_larga(destino).exists() {
        return Err(ErrorMover::DestinoYaExiste(format!(
            "El destino ya existe y no se sobrescribirá: {}",
            destino.display()
        )));
    }
    let parent = destino.parent().ok_or_else(|| {
        ErrorMover::Otro(format!(
            "Ruta destino sin carpeta padre: {}",
            destino.display()
        ))
    })?;
    fs::create_dir_all(sys::ruta_larga(parent)).map_err(|e| {
        ErrorMover::Otro(format!(
            "No se pudo crear carpeta '{}': {}",
            parent.display(),
            e
        ))
    })?;

    if !forzar_copia {
        match sys::rename_sin_sobrescribir(origen, destino) {
            Ok(()) => return Ok(()),
            Err(e) if es_error_destino_existe(&e) => {
                return Err(ErrorMover::DestinoYaExiste(format!(
                    "El destino ya existe y no se sobrescribirá: {}",
                    destino.display()
                )));
            }
            Err(e) if matches!(e.raw_os_error(), Some(17) | Some(18)) => {
                // Cruce de volumen: continuar por la ruta de copia verificada.
            }
            Err(e) => {
                return Err(ErrorMover::Otro(format!(
                    "Error moviendo '{}' -> '{}': {}",
                    origen.display(),
                    destino.display(),
                    e
                )));
            }
        }
    }

    if sys::es_reparse_point(origen) {
        return Err(ErrorMover::Otro(format!(
            "No se mueve '{}' entre volúmenes porque es un enlace o reparse point.",
            origen.display()
        )));
    }

    let src_l = sys::ruta_larga(origen);
    let meta = fs::symlink_metadata(&src_l).map_err(|e| {
        ErrorMover::Otro(format!(
            "Error leyendo '{}' para mover entre volúmenes: {}",
            origen.display(),
            e
        ))
    })?;

    if meta.is_dir() {
        if let Some(rp) = contiene_reparse_point(origen).map_err(ErrorMover::Otro)? {
            return Err(ErrorMover::Otro(format!(
                "No se movió '{}' entre volúmenes porque contiene un enlace/reparse point ('{}'); origen intacto.",
                origen.display(),
                rp.display()
            )));
        }

        let tmp_dir = crear_dir_temporal(parent).map_err(ErrorMover::Otro)?;
        if let Err(e) = copiar_dir_verificado(origen, &tmp_dir, fallo_en_bytes) {
            let _ = fs::remove_dir_all(sys::ruta_larga(&tmp_dir));
            return Err(ErrorMover::Otro(e));
        }

        match sys::rename_sin_sobrescribir(&tmp_dir, destino) {
            Ok(()) => {}
            Err(e) => {
                let _ = fs::remove_dir_all(sys::ruta_larga(&tmp_dir));
                if es_error_destino_existe(&e) {
                    return Err(ErrorMover::DestinoYaExiste(format!(
                        "El destino ya existe y no se sobrescribirá: {}",
                        destino.display()
                    )));
                }
                return Err(ErrorMover::Otro(format!(
                    "No se pudo completar movimiento de carpeta '{}': {}",
                    destino.display(),
                    e
                )));
            }
        }

        // Confirmar una vez más que no aparecieron enlaces antes de eliminar origen.
        if let Ok(Some(rp)) = contiene_reparse_point(origen) {
            return Err(ErrorMover::Otro(format!(
                "Se detectó enlace '{}' antes de borrar origen; copia en '{}' pero origen intacto.",
                rp.display(),
                destino.display()
            )));
        }

        fs::remove_dir_all(&src_l).map_err(|re| {
            ErrorMover::Otro(format!(
                "Carpeta copiada y verificada en '{}', pero no se pudo borrar origen '{}': {}",
                destino.display(),
                origen.display(),
                re
            ))
        })?;
        Ok(())
    } else {
        let tmp_file =
            copiar_y_verificar_archivo(origen, parent, fallo_en_bytes).map_err(ErrorMover::Otro)?;
        match sys::rename_sin_sobrescribir(&tmp_file, destino) {
            Ok(()) => {}
            Err(e) => {
                let _ = fs::remove_file(sys::ruta_larga(&tmp_file));
                if es_error_destino_existe(&e) {
                    return Err(ErrorMover::DestinoYaExiste(format!(
                        "El destino ya existe y no se sobrescribirá: {}",
                        destino.display()
                    )));
                }
                return Err(ErrorMover::Otro(format!(
                    "No se pudo renombrar temporal a '{}': {}",
                    destino.display(),
                    e
                )));
            }
        }

        if let Err(re) = fs::remove_file(&src_l) {
            if re.kind() == io::ErrorKind::PermissionDenied {
                sys::quitar_solo_lectura(origen);
                if fs::remove_file(&src_l).is_ok() {
                    return Ok(());
                }
            }
            let _ = fs::remove_file(sys::ruta_larga(destino));
            return Err(ErrorMover::Otro(format!(
                "No se pudo eliminar origen '{}' tras copia; destino temporal revertido: {}",
                origen.display(),
                re
            )));
        }
        Ok(())
    }
}

/// Mueve un archivo o carpeta creando el directorio destino si hace falta.
/// Nunca sobrescribe un destino existente y verifica copia + tamaño + MD5 en cruces de volumen.
pub fn mover_seguro(origen: &Path, destino: &Path) -> Result<(), String> {
    mover_seguro_interno(origen, destino, false, None).map_err(|e| match e {
        ErrorMover::DestinoYaExiste(m) | ErrorMover::Otro(m) => m,
    })
}

/// Mueve a `destino_base` o al siguiente nombre libre (`_v2`, `_v3`, ...) reintentando ante colisiones TOCTOU.
pub fn mover_seguro_libre(
    origen: &Path,
    destino_base: &Path,
    ocupados: Option<&HashSet<String>>,
) -> Result<PathBuf, String> {
    let mut locales = ocupados.cloned().unwrap_or_default();
    for _ in 0..500 {
        let cand = nombre_libre_con_ocupados(destino_base, Some(&locales))?;
        match mover_seguro_interno(origen, &cand, false, None) {
            Ok(()) => return Ok(cand),
            Err(ErrorMover::DestinoYaExiste(_)) => {
                locales.insert(clave_ruta(&cand));
            }
            Err(ErrorMover::Otro(m)) => return Err(m),
        }
    }
    Err(format!(
        "No se logró mover '{}' sin colisión de destino",
        origen.display()
    ))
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
        assert_eq!(
            nombre_libre_con_ocupados(&base, Some(&ocupados)).unwrap(),
            v4
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mover_seguro_no_sobrescribe_en_copia_forzada() {
        let dir = std::env::temp_dir().join(format!("ord_test_mov_noov_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("origen.txt");
        let dst = dir.join("destino.txt");
        fs::write(&src, b"contenido_origen").unwrap();
        fs::write(&dst, b"contenido_previo_intacto").unwrap();

        let res = mover_seguro_interno(&src, &dst, true, None);
        assert!(matches!(res, Err(ErrorMover::DestinoYaExiste(_))));
        assert_eq!(fs::read(&dst).unwrap(), b"contenido_previo_intacto");
        assert_eq!(fs::read(&src).unwrap(), b"contenido_origen");

        let dst_ok = dir.join("sub").join("destino_libre.txt");
        assert!(mover_seguro_interno(&src, &dst_ok, true, None).is_ok());
        assert!(!src.exists());
        assert_eq!(fs::read(&dst_ok).unwrap(), b"contenido_origen");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mover_seguro_fallo_a_mitad_de_copia_deja_origen_intacto() {
        let dir = std::env::temp_dir().join(format!("ord_test_mov_fail_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("grande.bin");
        let dst_dir = dir.join("dest");
        fs::create_dir_all(&dst_dir).unwrap();
        let dst = dst_dir.join("grande.bin");

        let data = vec![0xABu8; 200 * 1024];
        fs::write(&src, &data).unwrap();

        let res = mover_seguro_interno(&src, &dst, true, Some(65_536));
        assert!(matches!(res, Err(ErrorMover::Otro(_))));
        assert!(src.exists());
        assert_eq!(fs::read(&src).unwrap().len(), 200 * 1024);
        assert!(!dst.exists());
        // No deben quedar temporales huérfanos en dst_dir
        assert_eq!(fs::read_dir(&dst_dir).unwrap().count(), 0);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mover_seguro_carpeta_con_reparse_point_no_borra_origen() {
        let dir = std::env::temp_dir().join(format!("ord_test_mov_rp_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let target_real = dir.join("objetivo_real");
        fs::create_dir_all(&target_real).unwrap();
        fs::write(target_real.join("valioso.txt"), b"no_borrar").unwrap();

        let src_dir = dir.join("carpeta_origen");
        fs::create_dir_all(&src_dir).unwrap();
        fs::write(src_dir.join("normal.txt"), b"ok").unwrap();
        let junction = src_dir.join("enlace_j");

        let status = std::process::Command::new("cmd")
            .args(["/c", "mklink", "/J"])
            .arg(&junction)
            .arg(&target_real)
            .status()
            .unwrap();
        assert!(status.success(), "mklink /J debe funcionar en Windows");
        assert!(sys::es_reparse_point(&junction));

        let dst_dir = dir.join("carpeta_destino");
        let res = mover_seguro_interno(&src_dir, &dst_dir, true, None);
        assert!(matches!(res, Err(ErrorMover::Otro(_))));
        assert!(!dst_dir.exists());
        assert!(src_dir.join("normal.txt").exists());
        assert!(target_real.join("valioso.txt").exists());

        // Limpiar primero el junction sin borrar el target
        let _ = fs::remove_dir(&junction);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn test_mover_seguro_libre_colision_genera_sufijo() {
        let dir = std::env::temp_dir().join(format!("ord_test_mov_suf_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let src = dir.join("a.txt");
        let dst = dir.join("dest").join("a.txt");
        fs::create_dir_all(dst.parent().unwrap()).unwrap();
        fs::write(&src, b"nuevo").unwrap();
        fs::write(&dst, b"existente").unwrap();

        let final_dst = mover_seguro_libre(&src, &dst, None).unwrap();
        assert_eq!(final_dst, dir.join("dest").join("a_v2.txt"));
        assert!(!src.exists());
        assert_eq!(fs::read(&dst).unwrap(), b"existente");
        assert_eq!(fs::read(&final_dst).unwrap(), b"nuevo");

        let _ = fs::remove_dir_all(&dir);
    }
}
