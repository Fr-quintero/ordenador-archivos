use crate::core::bitacora::{
    escribir_bitacora, leer_bitacora, listar_bitacoras, ruta_bitacora_unica, RegistroBitacora,
};
use crate::core::common::{
    clave_ruta, es_descarga_en_curso, guardar_estado_json, leer_estado_json, mover_seguro,
    mutex_name_for_root, nombre_libre_con_ocupados, EstadoJson, MovimientoPlaneado,
    ResumenEjecucion,
};
use crate::core::config::ConfigDescargas;
use crate::core::drive::DriveGuard;
use crate::sys;
use chrono::{DateTime, Local};
use md5::{Digest, Md5};
use regex::Regex;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::{Instant, SystemTime};

pub const CAT_DOC: &str = "01_Documentos";
pub const CAT_SOFT: &str = "02_Instaladores_Software";
pub const CAT_ZIP: &str = "03_Comprimidos";
pub const CAT_MEDIA: &str = "04_Multimedia";
pub const CAT_CODE: &str = "05_Codigo_Proyectos";

pub const CATS: &[&str] = &[CAT_DOC, CAT_SOFT, CAT_ZIP, CAT_MEDIA, CAT_CODE];
pub const REP_DIR: &str = "_Reporte_Reorganizacion";
pub const DUP_DIR: &str = "_Duplicados_exactos";
pub const REV_DIR: &str = "_Para_Revisar";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModoDescargas {
    Ordenar,
    Simular,
    SoloRaiz,
    Revertir,
}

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

#[derive(Debug, Clone)]
pub struct OpcionesDescargas {
    pub root: PathBuf,
    pub modo: ModoDescargas,
    pub sin_drive: bool,
    pub origen_corrida: String, // "manual" | "automático"
    pub estado_path: Option<PathBuf>,
    pub bitacora_a_revertir: Option<PathBuf>,
    pub config: Option<ConfigDescargas>,
}

#[derive(Debug, Clone)]
pub struct EstadoDescargas {
    pub archivos_sueltos: usize,
    pub carpetas_sueltas: usize,
    pub ultima_limpieza: Option<String>,
    pub ultimo_origen: Option<String>,
    pub ultima_bitacora: Option<PathBuf>,
    pub ultima_revertible: Option<PathBuf>,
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

fn contiene_ext(lista: &[String], ext: &str) -> bool {
    lista.iter().any(|e| e.eq_ignore_ascii_case(ext))
}

fn es_excluida_rel(rel: &str, excluidas: &[String]) -> bool {
    if rel.is_empty() || rel == "." {
        return false;
    }
    let primero = rel.split(['\\', '/']).next().unwrap_or("");
    if excluidas.iter().any(|e| e.eq_ignore_ascii_case(primero)) {
        return true;
    }
    if primero.to_ascii_lowercase().starts_with(".tmp.drive") {
        return true;
    }
    false
}

fn rel_path(root: &Path, full: &Path) -> String {
    let clean = sys::sin_prefijo(full);
    let r_clean = sys::normalizar_raiz(root);
    match clean.strip_prefix(&r_clean) {
        Ok(p) => p.to_string_lossy().trim_start_matches(['\\', '/']).to_string(),
        Err(_) => clean.to_string_lossy().to_string(),
    }
}

fn extension_lower(path: &Path) -> String {
    path.extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{}", e.to_ascii_lowercase()))
        .unwrap_or_default()
}

fn file_stem_str(path: &Path) -> String {
    path.file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

fn file_name_str(path: &Path) -> String {
    path.file_name()
        .and_then(|s| s.to_str())
        .unwrap_or_default()
        .to_string()
}

fn fecha_mod_ymd(path: &Path) -> Option<String> {
    let meta = fs::metadata(sys::ruta_larga(path)).ok()?;
    let modified = meta.modified().ok()?;
    let dt: DateTime<Local> = modified.into();
    Some(dt.format("%Y%m%d").to_string())
}

#[derive(Clone)]
struct FileEntry {
    path: PathBuf,
    name: String,
    length: u64,
    modified: Option<SystemTime>,
}

fn get_arbol_archivos(root: &Path, excluidas: &[String]) -> Vec<FileEntry> {
    let mut res = Vec::new();
    let mut stack = vec![sys::normalizar_raiz(root)];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(sys::ruta_larga(&dir)) else {
            continue;
        };
        for ent in entries.flatten() {
            let full = sys::sin_prefijo(&ent.path());
            let rel = rel_path(root, &full);
            if es_excluida_rel(&rel, excluidas) {
                continue;
            }
            if sys::es_reparse_point(&full) {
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

fn md5_archivo(path: &Path) -> Result<String, String> {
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

struct Contexto<'a> {
    root: &'a Path,
    simular: bool,
    log_rows: Vec<RegistroBitacora>,
    movimientos: Vec<MovimientoPlaneado>,
    cuenta: HashMap<String, usize>,
    ocupados: HashSet<String>,
    desaparecidos: HashSet<String>,
    on_log: &'a dyn Fn(&str),
}

impl<'a> Contexto<'a> {
    fn existe_virtual(&self, p: &Path) -> bool {
        if self.ocupados.contains(&clave_ruta(p)) {
            return true;
        }
        if self.desaparecidos.contains(&clave_ruta(p)) {
            return false;
        }
        sys::ruta_larga(p).exists()
    }

    fn anota(&mut self, accion: &str, origen: &str, destino: &str, nota: &str) {
        let fecha = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
        self.log_rows.push(RegistroBitacora {
            fecha,
            accion: accion.to_string(),
            origen: origen.to_string(),
            destino: destino.to_string(),
            nota: nota.to_string(),
        });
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

    fn trae(&mut self, src: &Path, dst_completo: &Path, accion: &str, nota_inicial: &str) -> Option<PathBuf> {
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
        let dst = match nombre_libre_con_ocupados(dst_completo, Some(&self.ocupados)) {
            Ok(d) => d,
            Err(_) => {
                let rel_s = rel_path(self.root, src);
                self.anota("omitido_sin_nombre", &rel_s, "", "");
                return None;
            }
        };
        let mut nota = nota_inicial.to_string();
        if dst != dst_completo {
            nota = format!("{} (nombre ocupado -> _vN)", nota).trim().to_string();
        }
        let rel_s = rel_path(self.root, src);
        let rel_d = rel_path(self.root, &dst);

        if !self.simular {
            if let Err(err) = mover_seguro(src, &dst) {
                self.anota("ERROR_mover", &rel_s, &rel_d, &err);
                (self.on_log)(&format!("ERROR: {}", err));
                return None;
            }
        }
        self.anota(accion, &rel_s, &rel_d, &nota);
        self.ocupados.insert(clave_ruta(&dst));
        self.desaparecidos.insert(src_key);
        Some(dst)
    }

    fn trae_a_carpeta(&mut self, src: &Path, carpeta: &Path, accion: &str, nota: &str) -> Option<PathBuf> {
        let fname = src.file_name()?;
        let dst = carpeta.join(fname);
        self.trae(src, &dst, accion, nota)
    }
}

pub fn ejecutar_descargas(opts: &OpcionesDescargas, on_log: &dyn Fn(&str)) -> ResumenEjecucion {
    let t0 = Instant::now();
    let root = sys::normalizar_raiz(&opts.root);
    if !sys::ruta_larga(&root).exists() {
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDescargas::Simular,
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

    let mutex_name = mutex_name_for_root("OrdenarDescargas", &root);
    let mutex = sys::RunMutex::try_acquire(&mutex_name);
    if !mutex.is_acquired() {
        return ResumenEjecucion {
            simulacion: opts.modo == ModoDescargas::Simular,
            cambios: 0,
            errores: 1,
            segundos: 0,
            bitacora: None,
            movimientos: vec![],
            conteo: vec![],
            sin_clasificar: vec![],
            mensaje_error: Some("Ya hay otra limpieza de Descargas corriendo.".into()),
        };
    }

    let cfg = opts.config.clone().unwrap_or_default();
    if opts.modo == ModoDescargas::Revertir {
        return ejecutar_reversion_descargas(&root, opts, t0, on_log);
    }

    let simular = opts.modo == ModoDescargas::Simular;
    let solo_raiz = opts.modo == ModoDescargas::SoloRaiz;

    let _drive_guard = match DriveGuard::suspender_si_activo(!simular && !opts.sin_drive, on_log) {
        Ok(g) => g,
        Err(err) => {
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

    if !simular {
        for c in CATS {
            let p = root.join(c);
            if !sys::ruta_larga(&p).exists() {
                let _ = fs::create_dir_all(sys::ruta_larga(&p));
            }
        }
    }

    let mut ctx = Contexto {
        root: &root,
        simular,
        log_rows: Vec::new(),
        movimientos: Vec::new(),
        cuenta: HashMap::new(),
        ocupados: HashSet::new(),
        desaparecidos: HashSet::new(),
        on_log,
    };

    static RE_BASURA: OnceLock<Regex> = OnceLock::new();
    static RE_GENERICO: OnceLock<Regex> = OnceLock::new();
    static RE_NUMSUF: OnceLock<Regex> = OnceLock::new();
    static RE_YMD: OnceLock<Regex> = OnceLock::new();
    static RE_CAT_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_CAT_TOP: OnceLock<Regex> = OnceLock::new();
    static RE_DUP_SUF: OnceLock<Regex> = OnceLock::new();
    static RE_NORM_SEP: OnceLock<Regex> = OnceLock::new();
    static RE_BAD_CHARS: OnceLock<Regex> = OnceLock::new();

    let re_basura = RE_BASURA.get_or_init(|| {
        Regex::new(r"(?i)^(?:~\$|\._)|(?:\.DS_Store|Thumbs\.db)$|(?i)^desktop\.ini$").unwrap()
    });
    let re_generico = RE_GENERICO.get_or_init(|| {
        Regex::new(
            r"(?i)^(descarga|download|sin\s*t[ií]tulo|untitled|nuevo\s*documento|documento\s*\d*|imagen\s*\d*|image\s*\d*|scan(ned)?\s*\d*|archivo\s*\d*|file\s*\d*)$",
        )
        .unwrap()
    });
    let re_numsuf = RE_NUMSUF.get_or_init(|| Regex::new(r"\s*\((\d+)\)$").unwrap());
    let re_ymd = RE_YMD.get_or_init(|| Regex::new(r"^\d{8}[_ -]").unwrap());
    let re_cat_num = RE_CAT_NUM.get_or_init(|| Regex::new(r"^0[1-9]_").unwrap());
    let re_cat_top = RE_CAT_TOP.get_or_init(|| Regex::new(r"^0[1-5]_").unwrap());
    let re_dup_suf = RE_DUP_SUF
        .get_or_init(|| Regex::new(r"(?i)(_\d+| - copia| - copy| copia)$").unwrap());
    let re_norm_sep = RE_NORM_SEP.get_or_init(|| Regex::new(r"[\s_\-\.]+").unwrap());
    let re_bad_chars = RE_BAD_CHARS.get_or_init(|| Regex::new(r"[^\w\-\. ]+").unwrap());

    // ---- 1. Basura y archivos 0 B
    on_log("[1/7] Limpiando basura y archivos de 0 bytes...");
    let ahora = SystemTime::now();
    let min_basura_secs = cfg.dias_basura_minutos.saturating_mul(60);
    let mut vacios = Vec::new();
    for f in get_arbol_archivos(&root, &cfg.excluidas) {
        let rel = rel_path(&root, &f.path);
        if es_descarga_en_curso(&f.name) {
            ctx.anota("omitido_descarga_en_curso", &rel, "", "");
            continue;
        }
        if re_basura.is_match(&f.name) {
            if !rel.contains('\\') && f.name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            if let Some(m) = f.modified {
                if let Ok(elapsed) = ahora.duration_since(m) {
                    if elapsed.as_secs() < min_basura_secs {
                        ctx.anota("omitido_basura_reciente", &rel, "", "archivo reciente");
                        continue;
                    }
                }
            }
            ctx.anota("eliminar_basura", &rel, "", &format!("{} B", f.length));
            ctx.desaparecidos.insert(clave_ruta(&f.path));
            if !simular {
                sys::quitar_solo_lectura(&f.path);
                if let Err(e) = fs::remove_file(sys::ruta_larga(&f.path)) {
                    ctx.anota("ERROR_borrar", &rel, "", &e.to_string());
                }
            }
        } else if f.length == 0 {
            let ext = extension_lower(&f.path);
            if ext != ".lock" && !ext.is_empty() {
                vacios.push(f.path);
            }
        }
    }
    let dir_vacios = root.join(REV_DIR).join("vacios_0B");
    for vp in vacios {
        if sys::ruta_larga(&vp).exists() {
            ctx.trae_a_carpeta(&vp, &dir_vacios, "cuarentena_vacio", "");
        }
    }

    // ---- 2. Archivos sueltos en la raíz
    on_log("[2/7] Clasificando archivos sueltos de la raíz...");
    if let Ok(entries) = fs::read_dir(sys::ruta_larga(&root)) {
        let mut items: Vec<_> = entries.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for ent in items {
            let path = sys::sin_prefijo(&ent.path());
            let Ok(meta) = ent.metadata() else { continue };
            if meta.is_dir() {
                continue;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            let upper = name.to_ascii_uppercase();
            if es_descarga_en_curso(&name)
                || name.eq_ignore_ascii_case("desktop.ini")
                || upper.contains("ORDENAR")
                || name.to_ascii_lowercase().starts_with("00 - ")
            {
                continue;
            }
            let ext = extension_lower(&path);
            let destino_dir = if contiene_ext(&cfg.ext_iso, &ext) {
                Some(root.join(CAT_SOFT).join("Imagenes_ISO"))
            } else if contiene_ext(&cfg.ext_soft, &ext) {
                Some(root.join(CAT_SOFT))
            } else if contiene_ext(&cfg.ext_zip, &ext) {
                Some(root.join(CAT_ZIP))
            } else if contiene_ext(&cfg.ext_media, &ext) {
                Some(root.join(CAT_MEDIA))
            } else if contiene_ext(&cfg.ext_code, &ext) {
                Some(root.join(CAT_CODE))
            } else if contiene_ext(&cfg.ext_doc, &ext) {
                Some(root.join(CAT_DOC))
            } else {
                None
            };

            if let Some(dir_dest) = destino_dir {
                let mut nombre_final = name.clone();
                if contiene_ext(&cfg.ext_media, &ext) {
                    if let Some(mt) = fecha_mod_ymd(&path) {
                        if !re_ymd.is_match(&nombre_final) {
                            nombre_final = format!("{}_{}", mt, nombre_final);
                        }
                    }
                }
                ctx.trae(&path, &dir_dest.join(nombre_final), "clasificar", "");
            } else {
                ctx.anota("sin_categoria", &name, "", &format!("extension {}", ext));
            }
        }
    }

    // ---- 3. Carpetas sueltas en la raíz
    on_log("[3/7] Clasificando carpetas sueltas de la raíz...");
    if let Ok(entries) = fs::read_dir(sys::ruta_larga(&root)) {
        let mut items: Vec<_> = entries.flatten().collect();
        items.sort_by_key(|e| e.file_name());
        for ent in items {
            let path = sys::sin_prefijo(&ent.path());
            if sys::es_reparse_point(&path) {
                continue;
            }
            let Ok(meta) = ent.metadata() else { continue };
            if !meta.is_dir() {
                continue;
            }
            let name = ent.file_name().to_string_lossy().to_string();
            let lower = name.to_ascii_lowercase();
            let upper = name.to_ascii_uppercase();
            if CATS.iter().any(|c| c.eq_ignore_ascii_case(&name))
                || cfg.excluidas.iter().any(|e| e.eq_ignore_ascii_case(&name))
                || lower.starts_with(".tmp.drive")
                || name.starts_with('.')
                || name.starts_with('_')
                || lower.starts_with("00 - ")
                || upper.contains("ORDENAR")
            {
                continue;
            }
            ctx.trae_a_carpeta(&path, &root.join(CAT_DOC), "clasificar_carpeta", "");
        }
    }

    // ---- 4. Reubicar ISO / comprimidos dentro de 01_Documentos
    on_log("[4/7] Reubicando ISO y comprimidos dentro de 01_Documentos...");
    let doc_root = root.join(CAT_DOC);
    if sys::ruta_larga(&doc_root).exists() {
        if let Ok(entries) = fs::read_dir(sys::ruta_larga(&doc_root)) {
            for ent in entries.flatten() {
                let path = sys::sin_prefijo(&ent.path());
                let Ok(meta) = ent.metadata() else { continue };
                let name = ent.file_name().to_string_lossy().to_string();
                if meta.is_dir() {
                    if name.eq_ignore_ascii_case("ventoy-1.1.17-windows") {
                        ctx.trae_a_carpeta(&path, &root.join(CAT_SOFT), "reubicar", "");
                    } else if ["ISO", "7Z", "RAR", "ZIP"]
                        .iter()
                        .any(|s| s.eq_ignore_ascii_case(&name))
                    {
                        let sub = if name.eq_ignore_ascii_case("ISO") {
                            root.join(CAT_SOFT).join("Imagenes_ISO")
                        } else {
                            root.join(CAT_ZIP).join(&name)
                        };
                        ctx.trae_a_carpeta(&path, &sub, "reubicar", "");
                    }
                } else {
                    let ext = extension_lower(&path);
                    if contiene_ext(&cfg.ext_iso, &ext) {
                        ctx.trae_a_carpeta(
                            &path,
                            &root.join(CAT_SOFT).join("Imagenes_ISO"),
                            "clasificar",
                            "",
                        );
                    } else if contiene_ext(&cfg.ext_zip, &ext) {
                        ctx.trae_a_carpeta(&path, &root.join(CAT_ZIP), "clasificar", "");
                    }
                }
            }
        }
    }

    // ---- 5. Ordenar interior de 01_Documentos
    if !solo_raiz {
        on_log("[5/7] Ordenando el interior de 01_Documentos...");
        if sys::ruta_larga(&doc_root).exists() {
            let mut tematicas = Vec::new();
            if let Ok(entries) = fs::read_dir(sys::ruta_larga(&doc_root)) {
                for ent in entries.flatten() {
                    if ent.metadata().map(|m| m.is_dir()).unwrap_or(false) {
                        let name = ent.file_name().to_string_lossy().to_string();
                        if re_cat_num.is_match(&name) {
                            tematicas.push(name);
                        }
                    }
                }
            }
            tematicas.sort();

            static RE_COT: OnceLock<Regex> = OnceLock::new();
            static RE_ORD: OnceLock<Regex> = OnceLock::new();
            static RE_REP: OnceLock<Regex> = OnceLock::new();
            static RE_PER: OnceLock<Regex> = OnceLock::new();

            let re_cot = RE_COT.get_or_init(|| {
                Regex::new(r"(?i)cotizac|complemento|confirmaci|proveedor|oferta|comparativ")
                    .unwrap()
            });
            let re_ord = RE_ORD.get_or_init(|| {
                Regex::new(r"(?i)^OT[ _\-]|^OT\d|\bPAQUETE\b|^REV_|contrato|dossier|obra en proceso|orden(es)? de trabajo|claves|p\.?u\.?$").unwrap()
            });
            let re_rep = RE_REP.get_or_init(|| {
                Regex::new(
                    r"(?i)^RD|reporte|pue|dashboard|bitacora|^PE$|^PU$|analisis|retroactiv|actividades",
                )
                .unwrap()
            });
            let re_per = RE_PER.get_or_init(|| {
                Regex::new(r"(?i)^(aurelio|lorenzo|miguel|emilio|frank|mariana|jose|luis|juan|carlos|daniel|sergio|ricardo|alberto|gerardo)\b").unwrap()
            });

            let carpeta_tematica = |nombre: &str| -> Option<String> {
                for t in &tematicas {
                    if t.to_ascii_uppercase().contains("COTIZAC") && re_cot.is_match(nombre) {
                        return Some(t.clone());
                    }
                    if t.to_ascii_uppercase().contains("ORDENES") && re_ord.is_match(nombre) {
                        return Some(t.clone());
                    }
                    if t.to_ascii_uppercase().contains("REPORTES") && re_rep.is_match(nombre) {
                        return Some(t.clone());
                    }
                    if t.to_ascii_uppercase().contains("PERSONA") && re_per.is_match(nombre) {
                        return Some(t.clone());
                    }
                }
                None
            };

            let bucket_de = |ext: &str| -> &'static str {
                match ext {
                    ".xlsx" | ".xlsm" => "XLSX",
                    ".xls" => "XLS",
                    ".csv" => "CSV",
                    ".pdf" => "PDF",
                    ".doc" | ".docx" | ".rtf" => "DOCX",
                    ".ppt" | ".pptx" => "PPTX",
                    ".xml" => "XML",
                    ".txt" | ".md" => "TXT",
                    ".png" | ".jpg" | ".jpeg" | ".gif" | ".bmp" | ".svg" => "Imagenes",
                    ".exe" | ".msi" => "EXE",
                    ".log" => "LOG",
                    ".url" => "URL",
                    _ => "Otros",
                }
            };

            let ignorar_dirs = [
                "Otros", "URL", "LOG", "PDF", "XLSX", "XLS", "DOCX", "PPTX", "XML", "TXT", "CSV",
                "Imagenes", "EXE",
            ];

            if let Ok(entries) = fs::read_dir(sys::ruta_larga(&doc_root)) {
                for ent in entries.flatten() {
                    let path = sys::sin_prefijo(&ent.path());
                    let Ok(meta) = ent.metadata() else { continue };
                    let name = ent.file_name().to_string_lossy().to_string();
                    if meta.is_dir() {
                        if re_cat_num.is_match(&name)
                            || ignorar_dirs.iter().any(|d| d.eq_ignore_ascii_case(&name))
                        {
                            continue;
                        }
                        if let Some(dest) = carpeta_tematica(&name) {
                            ctx.trae_a_carpeta(&path, &doc_root.join(dest), "ordenar_documentos", "");
                        } else {
                            let rel = rel_path(&root, &path);
                            ctx.anota(
                                "sin_clasificar_carpeta",
                                &rel,
                                "",
                                "no coincide con ninguna categoria",
                            );
                        }
                    } else {
                        if es_descarga_en_curso(&name) {
                            continue;
                        }
                        let ext = extension_lower(&path);
                        if contiene_ext(&cfg.ext_iso, &ext) {
                            ctx.trae_a_carpeta(
                                &path,
                                &root.join(CAT_SOFT).join("Imagenes_ISO"),
                                "ordenar_documentos",
                                "",
                            );
                            continue;
                        }
                        if contiene_ext(&cfg.ext_zip, &ext) {
                            ctx.trae_a_carpeta(&path, &root.join(CAT_ZIP), "ordenar_documentos", "");
                            continue;
                        }
                        if contiene_ext(&cfg.ext_soft, &ext) {
                            ctx.trae_a_carpeta(
                                &path,
                                &root.join(CAT_SOFT),
                                "ordenar_documentos",
                                "",
                            );
                            continue;
                        }
                        let bdir = doc_root.join(bucket_de(&ext));
                        if !simular && !sys::ruta_larga(&bdir).exists() {
                            let _ = fs::create_dir_all(sys::ruta_larga(&bdir));
                        }
                        ctx.trae_a_carpeta(&path, &bdir, "ordenar_documentos", "");
                    }
                }
            }
        }
    }

    // ---- 6. Duplicados exactos en la misma carpeta
    on_log("[6/7] Buscando duplicados exactos en la misma carpeta...");
    let limite: u64 = cfg.limite_duplicados_mb.saturating_mul(1024 * 1024);
    let mut por_tam: HashMap<u64, Vec<FileEntry>> = HashMap::new();
    for f in get_arbol_archivos(&root, &cfg.excluidas) {
        if ctx.desaparecidos.contains(&clave_ruta(&f.path)) {
            continue;
        }
        if f.length > 0 && f.length <= limite {
            por_tam.entry(f.length).or_default().push(f);
        }
    }
    let normaliza = |s: &str| -> String {
        let s1 = re_numsuf.replace_all(s, "");
        let s2 = re_dup_suf.replace_all(&s1, "");
        let s3 = re_norm_sep.replace_all(&s2, "");
        s3.to_lowercase()
    };

    for (_, grupo) in por_tam {
        if grupo.len() < 2 {
            continue;
        }
        let mut por_hash: HashMap<String, Vec<FileEntry>> = HashMap::new();
        for f in grupo {
            if let Ok(h) = md5_archivo(&f.path) {
                por_hash.entry(h).or_default().push(f);
            }
        }
        for (_, iguales) in por_hash {
            if iguales.len() < 2 {
                continue;
            }
            let mut por_carpeta: HashMap<PathBuf, Vec<FileEntry>> = HashMap::new();
            for f in iguales {
                let parent = f.path.parent().unwrap_or(&root).to_path_buf();
                por_carpeta.entry(parent).or_default().push(f);
            }
            for (_, mut lista) in por_carpeta {
                if lista.len() < 2 {
                    continue;
                }
                lista.sort_by(|a, b| {
                    let a_suf = if re_numsuf.is_match(&file_stem_str(&a.path)) { 1 } else { 0 };
                    let b_suf = if re_numsuf.is_match(&file_stem_str(&b.path)) { 1 } else { 0 };
                    a_suf
                        .cmp(&b_suf)
                        .then_with(|| a.name.len().cmp(&b.name.len()))
                        .then_with(|| a.name.cmp(&b.name))
                });
                let keep_norm = normaliza(&file_stem_str(&lista[0].path));
                for m in lista.into_iter().skip(1) {
                    if normaliza(&file_stem_str(&m.path)) == keep_norm && sys::ruta_larga(&m.path).exists() {
                        let rel = rel_path(&root, &m.path);
                        let dst = root.join(DUP_DIR).join(&rel);
                        ctx.trae(&m.path, &dst, "duplicado_exacto", "");
                    }
                }
            }
        }
    }

    // ---- 7. Renombrado de genéricos y sufijos (N)
    on_log("[7/7] Renombrando nombres genéricos y sufijos (N)...");
    for f in get_arbol_archivos(&root, &cfg.excluidas) {
        if ctx.desaparecidos.contains(&clave_ruta(&f.path)) || !sys::ruta_larga(&f.path).exists() {
            continue;
        }
        let ext = extension_lower(&f.path);
        if ext == ".wmz" || ext == ".emz" {
            continue;
        }
        let ext_orig = f
            .path
            .extension()
            .and_then(|e| e.to_str())
            .map(|e| format!(".{}", e))
            .unwrap_or_default();
        let base = file_stem_str(&f.path);
        let limpio = re_numsuf.replace_all(&base, "").to_string();
        let cap_num = re_numsuf.captures(&base);
        let Some(mt) = fecha_mod_ymd(&f.path) else {
            continue;
        };
        let padre = f.path.parent().unwrap_or(&root);
        let es_generico = re_generico.is_match(&base) || re_generico.is_match(&limpio);
        let mut nuevo: Option<String> = None;

        if es_generico {
            if !re_ymd.is_match(&base) {
                let mut prefijo = String::new();
                let nombre_padre = file_name_str(padre);
                if padre != root && !re_cat_top.is_match(&nombre_padre) {
                    let mut lp = re_bad_chars.replace_all(&nombre_padre, "_").to_string();
                    if lp.chars().count() > 40 {
                        lp = lp.chars().take(40).collect();
                    }
                    prefijo = format!("{}_", lp);
                }
                let mut cand = format!("{}_{}{}{}", mt, prefijo, limpio, ext_orig);
                if let Some(cap) = cap_num {
                    if ctx.existe_virtual(&padre.join(&cand)) {
                        let cand_stem = Path::new(&cand)
                            .file_stem()
                            .and_then(|s| s.to_str())
                            .unwrap_or(&cand);
                        cand = format!("{}_v{}{}", cand_stem, &cap[1], ext_orig);
                    }
                }
                nuevo = Some(cand);
            }
        } else if let Some(cap) = cap_num {
            let mut cand = if re_ymd.is_match(&limpio) {
                format!("{}{}", limpio, ext_orig)
            } else {
                format!("{}_{}{}", mt, limpio, ext_orig)
            };
            if ctx.existe_virtual(&padre.join(&cand))
                || ctx.existe_virtual(&padre.join(format!("{}{}", limpio, ext_orig)))
            {
                let cand_stem = Path::new(&cand)
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or(&cand);
                cand = format!("{}_v{}{}", cand_stem, &cap[1], ext_orig);
            }
            nuevo = Some(cand);
        }

        if let Some(n_str) = nuevo {
            if n_str != f.name {
                ctx.trae(&f.path, &padre.join(n_str), "renombrar", "");
            }
        }
    }

    // ---- Podar carpetas vacías (hasta 5 pasadas)
    for _ in 0..5 {
        let mut algo = false;
        let mut todas = Vec::new();
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(sys::ruta_larga(&dir)) else {
                continue;
            };
            for ent in entries.flatten() {
                let full = sys::sin_prefijo(&ent.path());
                let rel = rel_path(&root, &full);
                if es_excluida_rel(&rel, &cfg.excluidas) || sys::es_reparse_point(&full) {
                    continue;
                }
                if ent.metadata().map(|m| m.is_dir()).unwrap_or(false) {
                    todas.push(full.clone());
                    stack.push(full);
                }
            }
        }
        todas.sort_by_key(|a| Reverse(a.as_os_str().len()));
        for c in todas {
            if ctx.desaparecidos.contains(&clave_ruta(&c)) {
                continue;
            }
            let leaf = file_name_str(&c);
            let es_raiz_cat = c.parent().is_some_and(|p| p == root)
                && CATS.iter().any(|ct| ct.eq_ignore_ascii_case(&leaf));
            if es_raiz_cat {
                continue;
            }
            if !sys::ruta_larga(&c).exists() {
                continue;
            }
            let Ok(mut rd) = fs::read_dir(sys::ruta_larga(&c)) else {
                continue;
            };
            if rd.next().is_some() {
                continue;
            }
            let rel = rel_path(&root, &c);
            ctx.anota("podar_carpeta_vacia", &rel, "", "");
            ctx.desaparecidos.insert(clave_ruta(&c));
            if !simular {
                sys::quitar_solo_lectura(&c);
                let _ = fs::remove_dir(sys::ruta_larga(&c));
            }
            algo = true;
        }
        if !algo {
            break;
        }
    }

    // ---- Guardar bitácora y estado
    let mut bitacora_path = None;
    if !simular && !ctx.log_rows.is_empty() {
        let rep = root.join(REP_DIR);
        let arch = ruta_bitacora_unica(&rep);
        if escribir_bitacora(&arch, &ctx.log_rows).is_ok() {
            bitacora_path = Some(arch);
        }
    }

    let hechos_keys = [
        "clasificar",
        "clasificar_carpeta",
        "ordenar_documentos",
        "reubicar",
        "renombrar",
        "duplicado_exacto",
        "cuarentena_vacio",
        "eliminar_basura",
        "podar_carpeta_vacia",
    ];
    let cambios: usize = hechos_keys
        .iter()
        .filter_map(|k| ctx.cuenta.get(*k))
        .sum();
    let errores: usize = ctx
        .cuenta
        .iter()
        .filter(|(k, _)| k.starts_with("ERROR_"))
        .map(|(_, v)| *v)
        .sum();

    if !simular {
        if let Some(ep) = &opts.estado_path {
            let tipo = match opts.modo {
                ModoDescargas::SoloRaiz => "raiz",
                _ => "ordenar",
            };
            let _ = guardar_estado_json(
                ep,
                &EstadoJson {
                    fecha: Local::now().format("%Y-%m-%dT%H:%M:%S").to_string(),
                    tipo: tipo.into(),
                    origen: opts.origen_corrida.clone(),
                    cambios,
                    errores,
                    bitacora: bitacora_path
                        .as_ref()
                        .map(|p| sys::sin_prefijo(p).to_string_lossy().to_string()),
                },
            );
        }
    }

    let mut conteo: Vec<(String, usize)> = ctx.cuenta.into_iter().collect();
    conteo.sort_by_key(|a| Reverse(a.1));

    ResumenEjecucion {
        simulacion: simular,
        cambios,
        errores,
        segundos: t0.elapsed().as_secs(),
        bitacora: bitacora_path,
        movimientos: ctx.movimientos,
        conteo,
        sin_clasificar: vec![],
        mensaje_error: None,
    }
}

fn podar_vacias_descargas(dir: &Path) -> bool {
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
            if !podar_vacias_descargas(&p) {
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

fn ejecutar_reversion_descargas(
    root: &Path,
    opts: &OpcionesDescargas,
    t0: Instant,
    on_log: &dyn Fn(&str),
) -> ResumenEjecucion {
    let rep_dir = root.join(REP_DIR);
    let bitacora = match &opts.bitacora_a_revertir {
        Some(p) => Some(p.clone()),
        None => listar_bitacoras(&rep_dir)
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
            mensaje_error: Some("No hay ninguna bitácora de Descargas pendiente por revertir.".into()),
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
            matches!(
                r.accion.as_str(),
                "clasificar"
                    | "clasificar_carpeta"
                    | "ordenar_documentos"
                    | "reubicar"
                    | "renombrar"
                    | "duplicado_exacto"
                    | "cuarentena_vacio"
            ) && !r.origen.is_empty()
                && !r.destino.is_empty()
        })
        .collect();
    mov_filas.reverse();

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
        "Revirtiendo {} movimientos de Descargas ({})...",
        mov_filas.len(),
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
            root.join(&f.destino)
        };
        let dst_orig = if p_ori.is_absolute() {
            p_ori
        } else {
            root.join(&f.origen)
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

    for dir in [DUP_DIR, REV_DIR] {
        let p = root.join(dir);
        if sys::ruta_larga(&p).exists() {
            let _ = podar_vacias_descargas(&p);
        }
    }
    for cat in CATS {
        let p = root.join(cat);
        if sys::ruta_larga(&p).exists() {
            let _ = podar_vacias_descargas(&p);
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
            "Reversión parcial ({} errores); la bitácora no se marcó como revertida.",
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

fn hay_listos_para_ordenar(root: &Path, excluidas: &[String]) -> bool {
    let Ok(entries) = fs::read_dir(sys::ruta_larga(root)) else {
        return false;
    };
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
            if !name.starts_with('.') && !name.starts_with('_') {
                return true;
            }
        } else if !es_descarga_en_curso(&name) && !sys::esta_en_uso(&path) {
            return true;
        }
    }
    false
}

/// Observa `opts.root` con eventos del SO y ordena automáticamente al detectar descargas nuevas tras estabilizarse.
pub fn vigilar_descargas(opts: &OpcionesVigilancia, on_log: &dyn Fn(&str)) -> Result<(), String> {
    use std::time::Duration;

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
        "Vigilando '{}' (espera {} s tras cada descarga nueva)...",
        root.display(),
        debounce_secs
    ));

    let mut pendiente_desde: Option<Instant> = if hay_listos_para_ordenar(&root, &cfg.excluidas) {
        Some(Instant::now())
    } else {
        None
    };

    loop {
        match watcher.wait(stop_event.as_ref(), 1000) {
            sys::WatchWait::Stopped => {
                on_log("Vigilancia detenida por solicitud del usuario.");
                break;
            }
            sys::WatchWait::Changed => {
                pendiente_desde = Some(Instant::now());
            }
            sys::WatchWait::Timeout => {}
            sys::WatchWait::Error => {
                std::thread::sleep(Duration::from_secs(2));
            }
        }

        if let Some(t0) = pendiente_desde {
            if t0.elapsed() >= debounce {
                if hay_listos_para_ordenar(&root, &cfg.excluidas) {
                    on_log("Nuevos archivos detectados en Descargas; ordenando...");
                    let res = ejecutar_descargas(
                        &OpcionesDescargas {
                            root: root.clone(),
                            modo: ModoDescargas::Ordenar,
                            sin_drive: opts.sin_drive || cfg.vigilar_omitir_drive,
                            origen_corrida: "vigilancia".into(),
                            estado_path: opts.estado_path.clone(),
                            bitacora_a_revertir: None,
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
                }
                pendiente_desde = None;
            }
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_descargas_simular_y_ordenar() {
        let root = std::env::temp_dir().join(format!("ord_test_desc_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("factura.pdf"), b"pdf contenido").unwrap();
        fs::write(root.join("instalador.exe"), b"exe").unwrap();
        fs::write(root.join("vacio.txt"), b"").unwrap();
        fs::write(root.join("descarga.xlsx"), b"xlsx").unwrap();
        fs::write(root.join("en_curso.crdownload"), b"tmp").unwrap();

        // Simular no debe mover nada
        let sim = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Simular,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert!(sim.mensaje_error.is_none());
        assert!(sim.cambios > 0);
        assert!(root.join("factura.pdf").exists());

        // Real
        let real = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert!(real.mensaje_error.is_none());
        assert_eq!(real.errores, 0);
        assert!(root.join(CAT_DOC).join("PDF").join("factura.pdf").exists());
        assert!(root.join(CAT_SOFT).join("instalador.exe").exists());
        assert!(root.join(REV_DIR).join("vacios_0B").join("vacio.txt").exists());
        assert!(root.join("en_curso.crdownload").exists());
        assert!(real.bitacora.is_some());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_duplicados_y_solo_raiz() {
        let root = std::env::temp_dir().join(format!("ord_test_dup_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("reporte.pdf"), b"mismo contenido").unwrap();
        fs::write(root.join("reporte (1).pdf"), b"mismo contenido").unwrap();
        fs::write(root.join("nota.txt"), b"texto").unwrap();

        let res = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::SoloRaiz,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(res.errores, 0);
        // En SoloRaiz, nota.txt queda directamente en 01_Documentos y no dentro de 01_Documentos\TXT
        assert!(root.join(CAT_DOC).join("nota.txt").exists());
        assert!(!root.join(CAT_DOC).join("TXT").join("nota.txt").exists());
        // Duplicado exacto movido a _Duplicados_exactos
        assert!(root.join(CAT_DOC).join("reporte.pdf").exists());
        assert!(root.join(DUP_DIR).join(CAT_DOC).join("reporte (1).pdf").exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_simulacion_detecta_colisiones() {
        let root = std::env::temp_dir().join(format!("ord_test_simcol_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(root.join(CAT_DOC)).unwrap();
        // Dos archivos en lugares distintos que terminan en 02_Instaladores_Software\Imagenes_ISO\disco.iso
        fs::write(root.join("disco.iso"), b"uno").unwrap();
        fs::write(root.join(CAT_DOC).join("disco.iso"), b"dos").unwrap();

        let sim = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Simular,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(sim.errores, 0);
        let destinos: Vec<&str> = sim.movimientos.iter().map(|m| m.destino.as_str()).collect();
        assert!(destinos.iter().any(|d| d.ends_with(r"Imagenes_ISO\disco.iso")));
        assert!(destinos.iter().any(|d| d.ends_with(r"Imagenes_ISO\disco_v2.iso")));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_descargas_ordenar_y_revertir() {
        let root = std::env::temp_dir().join(format!("ord_test_descrev_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        fs::write(root.join("contrato.pdf"), b"pdf").unwrap();
        fs::write(root.join("app.exe"), b"exe").unwrap();

        let ord = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Ordenar,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(ord.errores, 0);
        assert!(root.join(CAT_DOC).join("PDF").join("contrato.pdf").exists());
        assert!(root.join(CAT_SOFT).join("app.exe").exists());

        let rev = ejecutar_descargas(
            &OpcionesDescargas {
                root: root.clone(),
                modo: ModoDescargas::Revertir,
                sin_drive: true,
                origen_corrida: "manual".into(),
                estado_path: None,
                bitacora_a_revertir: None,
                config: None,
            },
            &|_| {},
        );
        assert_eq!(rev.errores, 0);
        assert!(root.join("contrato.pdf").exists());
        assert!(root.join("app.exe").exists());
        assert!(!root.join(CAT_DOC).exists());
        assert!(!root.join(CAT_SOFT).exists());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn test_vigilar_descargas_automatico() {
        let root = std::env::temp_dir().join(format!("ord_test_watch_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let root_w = root.clone();
        let handle = std::thread::spawn(move || {
            vigilar_descargas(
                &OpcionesVigilancia {
                    root: root_w,
                    sin_drive: true,
                    estado_path: None,
                    config: None,
                    notificar: false,
                    debounce_seg_override: Some(1),
                },
                &|_| {},
            )
        });

        // Esperar a que el watcher arranque y tome el mutex
        for _ in 0..30 {
            if vigilancia_activa(&root) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        assert!(vigilancia_activa(&root));

        // Simular una descarga nueva
        fs::write(root.join("nueva_descarga.pdf"), b"pdf nuevo").unwrap();

        let esperado = root.join(CAT_DOC).join("PDF").join("nueva_descarga.pdf");
        let mut movido = false;
        for _ in 0..60 {
            if esperado.exists() {
                movido = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }

        assert!(detener_vigilancia(&root));
        let res = handle.join().unwrap();
        assert!(res.is_ok());
        assert!(movido);

        let _ = fs::remove_dir_all(&root);
    }
}
