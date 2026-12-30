use crate::core::bitacora::{listar_bitacoras, EscritorBitacora, RegistroBitacora};
use crate::core::common::{
    clave_ruta, confinar_en_raiz, leer_estado_json, md5_archivo_exacto, mover_seguro_libre,
    nombre_libre_con_ocupados, MovimientoPlaneado,
};
use crate::core::descargas::{CAT_CODE, CAT_DOC, CAT_MEDIA, CAT_SOFT, CAT_ZIP, REP_DIR};
use crate::sys;
use chrono::{DateTime, Local};
use md5::{Digest, Md5};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

#[derive(Debug, Clone)]
pub struct EstadoDescargas {
    pub archivos_sueltos: usize,
    pub carpetas_sueltas: usize,
    pub ultima_limpieza: Option<String>,
    pub ultimo_origen: Option<String>,
    pub ultima_bitacora: Option<PathBuf>,
    pub ultima_revertible: Option<PathBuf>,
}

#[derive(Clone)]
pub(super) struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub length: u64,
    pub modified: Option<SystemTime>,
}

pub fn contar_pendientes(root: &Path) -> (usize, usize) {
    let fijos: &[&str] = &[
        CAT_DOC,
        CAT_SOFT,
        CAT_ZIP,
        CAT_MEDIA,
        CAT_CODE,
        "desktop.ini",
    ];
    let mut archivos = 0usize;
    let mut carpetas = 0usize;
    let Ok(entries) = fs::read_dir(sys::ruta_larga(root)) else {
        return (0, 0);
    };
    for ent in entries.flatten() {
        let name = ent.file_name().to_string_lossy().to_string();
        let lower = name.to_ascii_lowercase();
        if fijos.iter().any(|f| f.eq_ignore_ascii_case(&name))
            || name.starts_with('_')
            || lower.starts_with(".tmp.drive")
            || lower.starts_with("00 -")
        {
            continue;
        }
        if let Ok(meta) = ent.metadata() {
            if meta.is_dir() {
                carpetas += 1;
            } else {
                archivos += 1;
            }
        }
    }
    (archivos, carpetas)
}

pub fn obtener_estado_descargas(root: &Path, estado_json_path: Option<&Path>) -> EstadoDescargas {
    let (archivos_sueltos, carpetas_sueltas) = contar_pendientes(root);
    let rep_dir = root.join(REP_DIR);
    let bitacoras = listar_bitacoras(&rep_dir);
    let ultima_bitacora = bitacoras.first().map(|b| b.path.clone());
    let ultima_revertible = bitacoras
        .iter()
        .find(|b| !b.revertida)
        .map(|b| b.path.clone());

    let mut ultima_limpieza = None;
    let mut ultimo_origen = None;
    if let Some(ep) = estado_json_path {
        if let Some(e) = leer_estado_json(ep) {
            ultima_limpieza = Some(e.fecha);
            ultimo_origen = Some(e.origen);
        }
    }
    if ultima_limpieza.is_none() {
        if let Some(b) = bitacoras.first() {
            if let Some(mod_t) = b.modificada {
                let dt: DateTime<Local> = mod_t.into();
                ultima_limpieza = Some(dt.format("%Y-%m-%dT%H:%M:%S").to_string());
            }
        }
    }

    EstadoDescargas {
        archivos_sueltos,
        carpetas_sueltas,
        ultima_limpieza,
        ultimo_origen,
        ultima_bitacora,
        ultima_revertible,
    }
}

pub(super) fn contiene_ext(lista: &[String], ext: &str) -> bool {
    lista.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

pub(super) fn es_excluida_rel(rel: &str, excluidas: &[String]) -> bool {
    if rel.is_empty() || rel == "." {
        return false;
    }
    let primero = rel.split(['\\', '/']).next().unwrap_or("");
    if primero.eq_ignore_ascii_case(".ordenador")
        || excluidas.iter().any(|e| e.eq_ignore_ascii_case(primero))
    {
        return true;
    }
    primero.to_ascii_lowercase().starts_with(".tmp.drive")
}

pub(super) fn rel_path(root: &Path, full: &Path) -> String {
    let clean = sys::sin_prefijo(full);
    let r_clean = sys::normalizar_raiz(root);
    match clean.strip_prefix(&r_clean) {
        Ok(p) => p
            .to_string_lossy()
            .trim_start_matches(['\\', '/'])
            .to_string(),
        Err(_) => clean.to_string_lossy().to_string(),
    }
}

pub(super) fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default()
}

pub(super) fn file_stem_str(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

pub(super) fn file_name_str(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

pub(super) fn fecha_mod_ymd(path: &Path) -> Option<String> {
    let meta = fs::metadata(sys::ruta_larga(path)).ok()?;
    let modified = meta.modified().ok()?;
    let dt: DateTime<Local> = modified.into();
    Some(dt.format("%Y%m%d").to_string())
}

pub(super) fn get_arbol_archivos(root: &Path, excluidas: &[String]) -> Vec<FileEntry> {
    let mut res = Vec::new();
    let mut stack = vec![sys::normalizar_raiz(root)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(sys::ruta_larga(&dir)) else {
            continue;
        };
        for ent in entries.flatten() {
            let full = sys::sin_prefijo(&ent.path());
            let rel = rel_path(root, &full);
            if es_excluida_rel(&rel, excluidas) || sys::es_reparse_point(&full) {
                continue;
            }
            let Ok(meta) = ent.metadata() else {
                continue;
            };
            if meta.is_dir() {
                stack.push(full);
            } else {
                res.push(FileEntry {
                    name: ent.file_name().to_string_lossy().to_string(),
                    path: full,
                    length: meta.len(),
                    modified: meta.modified().ok(),
                });
            }
        }
    }
    res
}

pub(super) fn md5_archivo(path: &Path) -> Result<String, String> {
    let mut file = fs::File::open(sys::ruta_larga(path))
        .map_err(|e| format!("No se pudo abrir '{}' para MD5: {}", path.display(), e))?;
    let mut hasher = Md5::new();
    let mut buf = [0u8; 65536];
    loop {
        let n = file
            .read(&mut buf)
            .map_err(|e| format!("Error leyendo '{}': {}", path.display(), e))?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(format!("{:x}", hasher.finalize()))
}

pub(super) struct Contexto<'a> {
    pub root: &'a Path,
    pub root_canon: PathBuf,
    pub simular: bool,
    pub bitacora: Option<EscritorBitacora>,
    pub movimientos: Vec<MovimientoPlaneado>,
    pub cuenta: HashMap<String, usize>,
    pub ocupados: HashSet<String>,
    pub desaparecidos: HashSet<String>,
    pub registros_escritos: usize,
    pub error_fatal: Option<String>,
    pub on_log: &'a dyn Fn(&str),
}

impl<'a> Contexto<'a> {
    pub fn new(
        root: &'a Path,
        root_canon: PathBuf,
        simular: bool,
        bitacora: Option<EscritorBitacora>,
        on_log: &'a dyn Fn(&str),
    ) -> Self {
        Self {
            root,
            root_canon,
            simular,
            bitacora,
            movimientos: Vec::new(),
            cuenta: HashMap::new(),
            ocupados: HashSet::new(),
            desaparecidos: HashSet::new(),
            registros_escritos: 0,
            error_fatal: None,
            on_log,
        }
    }

    pub fn existe_virtual(&self, p: &Path) -> bool {
        if self.ocupados.contains(&clave_ruta(p)) {
            return true;
        }
        if self.desaparecidos.contains(&clave_ruta(p)) {
            return false;
        }
        sys::ruta_larga(p).exists()
    }

    pub fn anota_con_identidad(
        &mut self,
        accion: &str,
        origen: &str,
        destino: &str,
        nota: &str,
        tamano: Option<u64>,
        hash_md5: String,
    ) {
        if self.error_fatal.is_some() {
            return;
        }
        let fecha = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        let reg = RegistroBitacora {
            fecha,
            accion: accion.to_string(),
            origen: origen.to_string(),
            destino: destino.to_string(),
            nota: nota.to_string(),
            tamano,
            hash_md5,
        };

        if let Some(ref mut writer) = self.bitacora {
            if let Err(e) = writer.registrar(&reg) {
                let msg = format!(
                    "Error escribiendo bitácora tras {} registros ({}): {}",
                    self.registros_escritos, origen, e
                );
                (self.on_log)(&format!("ERROR FATAL: {}", msg));
                self.error_fatal = Some(msg);
                return;
            }
        }

        self.registros_escritos += 1;
        *self.cuenta.entry(accion.to_string()).or_insert(0) += 1;

        if matches!(
            accion,
            "clasificar"
                | "clasificar_carpeta"
                | "ordenar_documentos"
                | "reubicar"
                | "renombrar"
                | "duplicado_exacto"
                | "cuarentena_vacio"
                | "cuarentena_basura"
                | "eliminar_basura"
                | "podar_carpeta_vacia"
        ) {
            self.movimientos.push(MovimientoPlaneado {
                accion: accion.to_string(),
                origen: origen.to_string(),
                destino: destino.to_string(),
                nota: nota.to_string(),
            });
        }
    }

    pub fn anota(&mut self, accion: &str, origen: &str, destino: &str, nota: &str) {
        self.anota_con_identidad(accion, origen, destino, nota, None, String::new());
    }

    pub fn trae(
        &mut self,
        src: &Path,
        dst_completo: &Path,
        accion: &str,
        nota_inicial: &str,
    ) -> Option<PathBuf> {
        if self.error_fatal.is_some() {
            return None;
        }
        let src_key = clave_ruta(src);
        if self.desaparecidos.contains(&src_key) || !sys::ruta_larga(src).exists() {
            return None;
        }
        let is_dir = fs::metadata(sys::ruta_larga(src))
            .map(|m| m.is_dir())
            .unwrap_or(false);
        if !is_dir && sys::esta_en_uso(src) {
            let rel_s = rel_path(self.root, src);
            self.anota("omitido_en_uso", &rel_s, "", "abierto en otro programa");
            return None;
        }

        if let Err(err) = confinar_en_raiz(&self.root_canon, dst_completo, "descargas.destino") {
            let rel_s = rel_path(self.root, src);
            let rel_d = rel_path(self.root, dst_completo);
            self.anota("ERROR_ruta_fuera_raiz", &rel_s, &rel_d, &err);
            (self.on_log)(&format!("ERROR: {}", err));
            return None;
        }

        let (tamano, hash_md5) = if !self.simular {
            if is_dir {
                (None, "DIR".to_string())
            } else {
                match md5_archivo_exacto(src) {
                    Ok((sz, h)) => (Some(sz), h),
                    Err(err) => {
                        let rel_s = rel_path(self.root, src);
                        let rel_d = rel_path(self.root, dst_completo);
                        self.anota("ERROR_leer_hash", &rel_s, &rel_d, &err);
                        (self.on_log)(&format!("ERROR: {}", err));
                        return None;
                    }
                }
            }
        } else {
            (None, String::new())
        };

        let dst = if !self.simular {
            match mover_seguro_libre(src, dst_completo, Some(&self.ocupados)) {
                Ok(d) => d,
                Err(err) => {
                    let rel_s = rel_path(self.root, src);
                    let rel_d = rel_path(self.root, dst_completo);
                    self.anota("ERROR_mover", &rel_s, &rel_d, &err);
                    (self.on_log)(&format!("ERROR: {}", err));
                    return None;
                }
            }
        } else {
            match nombre_libre_con_ocupados(dst_completo, Some(&self.ocupados)) {
                Ok(d) => d,
                Err(_) => {
                    let rel_s = rel_path(self.root, src);
                    self.anota("omitido_sin_nombre", &rel_s, "", "");
                    return None;
                }
            }
        };
        let mut nota = nota_inicial.to_string();
        if dst != dst_completo {
            nota = format!("{} (nombre ocupado -> _vN)", nota)
                .trim()
                .to_string();
        }
        let rel_s = rel_path(self.root, src);
        let rel_d = rel_path(self.root, &dst);

        self.anota_con_identidad(accion, &rel_s, &rel_d, &nota, tamano, hash_md5);
        self.ocupados.insert(clave_ruta(&dst));
        self.desaparecidos.insert(src_key);
        Some(dst)
    }

    pub fn trae_a_carpeta(
        &mut self,
        src: &Path,
        carpeta: &Path,
        accion: &str,
        nota: &str,
    ) -> Option<PathBuf> {
        let fname = src.file_name()?;
        let dst = carpeta.join(fname);
        self.trae(src, &dst, accion, nota)
    }
}

pub(super) fn regex_ymd() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"^\d{8}[_ -]").unwrap())
}

pub(super) fn regex_numsuf() -> &'static Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| Regex::new(r"\s*\((\d+)\)$").unwrap())
}

use regex::Regex;
