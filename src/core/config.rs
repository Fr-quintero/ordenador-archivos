use crate::core::common::validar_relativa_segura;
use crate::sys;
use regex::Regex;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

static CFG_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReglaRegex {
    pub patron: String,
    pub categoria: String,
}

fn default_antiguedad_basura_minutos() -> u64 {
    10
}

fn default_vigilar_debounce_seg() -> u64 {
    5
}

fn default_vigilar_omitir_drive() -> bool {
    true
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigDescargas {
    pub excluidas: Vec<String>,
    pub ext_doc: Vec<String>,
    pub ext_soft: Vec<String>,
    pub ext_iso: Vec<String>,
    pub ext_zip: Vec<String>,
    pub ext_media: Vec<String>,
    pub ext_code: Vec<String>,
    pub limite_duplicados_mb: u64,
    #[serde(
        default = "default_antiguedad_basura_minutos",
        alias = "dias_basura_minutos"
    )]
    pub antiguedad_basura_minutos: u64,
    #[serde(default = "default_vigilar_debounce_seg")]
    pub vigilar_debounce_seg: u64,
    #[serde(default = "default_vigilar_omitir_drive")]
    pub vigilar_omitir_drive: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ConfigDocumentos {
    pub no_tocar: Vec<String>,
    pub categorias: HashMap<String, String>,
    pub plan_fijo: HashMap<String, String>,
    pub reglas_nombre: Vec<ReglaRegex>,
    pub reglas_ext: HashMap<String, String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct AppConfig {
    pub descargas: ConfigDescargas,
    pub documentos: ConfigDocumentos,
}

impl Default for ConfigDescargas {
    fn default() -> Self {
        Self {
            excluidas: vec![
                "_Ordenar".into(),
                "_Reporte_Reorganizacion".into(),
                "_Duplicados_exactos".into(),
                "_Para_Revisar".into(),
                ".ordenador".into(),
            ],
            ext_doc: [
                ".pdf", ".doc", ".docx", ".rtf", ".odt", ".xls", ".xlsx", ".xlsm", ".csv",
                ".ppt", ".pptx", ".txt", ".md", ".xml", ".htm", ".html", ".msg", ".eml", ".one",
                ".vsdx", ".epub",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            ext_soft: [".exe", ".msi", ".msix", ".appx", ".msu"]
                .into_iter()
                .map(String::from)
                .collect(),
            ext_iso: [".iso", ".img", ".vhd", ".vhdx", ".wim", ".esd"]
                .into_iter()
                .map(String::from)
                .collect(),
            ext_zip: [
                ".zip", ".rar", ".7z", ".tar", ".gz", ".tgz", ".xz", ".bz2", ".001",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            ext_media: [
                ".png", ".jpg", ".jpeg", ".gif", ".bmp", ".svg", ".webp", ".ico", ".tif", ".tiff",
                ".heic", ".mp4", ".mkv", ".avi", ".mov", ".wmv", ".webm", ".mp3", ".wav", ".flac",
                ".m4a", ".ogg",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            ext_code: [
                ".py", ".js", ".ts", ".sh", ".ps1", ".bat", ".cmd", ".sql", ".json", ".yml",
                ".yaml", ".java", ".cs", ".php", ".rb", ".go", ".rs", ".c", ".cpp", ".h",
                ".excalidraw", ".ipynb",
            ]
            .into_iter()
            .map(String::from)
            .collect(),
            limite_duplicados_mb: 60,
            antiguedad_basura_minutos: default_antiguedad_basura_minutos(),
            vigilar_debounce_seg: default_vigilar_debounce_seg(),
            vigilar_omitir_drive: default_vigilar_omitir_drive(),
        }
    }
}

impl Default for ConfigDocumentos {
    fn default() -> Self {
        let no_tocar = [
            "01 PROYECTOS",
            "Archivos de Outlook",
            "Virtual Machines",
            "WindowsPowerShell",
            "PowerShell",
            "Plantillas personalizadas de Office",
            "Grabaciones de sonido",
            "Dell",
            "deepseek-harness",
            "desktop.ini",
        ]
        .into_iter()
        .map(String::from)
        .collect();

        let categorias: HashMap<String, String> = [
            ("COT", "02 COTIZACIONES"),
            ("DEF", "03 DEFLACTACIONES"),
            ("OT", "04 ORDENES DE TRABAJO"),
            ("SAN", "05 SANCIONES DE CAMPO"),
            ("REP", "06 REPORTES DIARIOS"),
            ("PTE", "07 PTE"),
            ("GEN", "08 GENERADORES - PLANTILLAS TIPO"),
            ("VIA", "09 VIATICOS"),
            ("INS", "10 NAOS INSTITUCIONAL"),
            ("SIS", "11 SISTEMAS Y SCRIPTS"),
            ("RES", "12 RESPALDOS Y COMPRIMIDOS"),
            ("INST", "13 INSTALADORES Y DRIVERS"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let plan_fijo: HashMap<String, String> = [
            ("Cotizaciones", "02 COTIZACIONES"),
            (
                "OT 03 22.10.2026",
                r"02 COTIZACIONES\OT-03 Deflactaciones y cotizaciones 22.10.2026",
            ),
            (
                "OT 03 22.10.2026.zip",
                r"02 COTIZACIONES\OT-03 Deflactaciones y cotizaciones 22.10.2026.zip",
            ),
            ("Deflactar", "03 DEFLACTACIONES"),
            (
                "ORDENES DE TRABAJO",
                r"04 ORDENES DE TRABAJO\Catalogo de OTs RO-4818",
            ),
            (
                "OT 04 y OT 05",
                r"04 ORDENES DE TRABAJO\OT-04 y OT-05 Materiales y Anexo C-1",
            ),
            ("SANCIONES DE CAMPO", "05 SANCIONES DE CAMPO"),
            ("REPORTES DIARIOS", "06 REPORTES DIARIOS"),
            ("PTE\u{00B4}s", "07 PTE"),
            ("TIPOS DE GENERADORES", "08 GENERADORES - PLANTILLAS TIPO"),
            ("VIATICOS", "09 VIATICOS"),
            ("IDENTIDAD NAOS", r"10 NAOS INSTITUCIONAL\Identidad de marca"),
            ("Reuniones", r"10 NAOS INSTITUCIONAL\Reuniones"),
            (
                "arreglar-carpetas-outlook.js",
                r"11 SISTEMAS Y SCRIPTS\Scripts Outlook\arreglar-carpetas-outlook.js",
            ),
            (
                "reglas-outlook.js",
                r"11 SISTEMAS Y SCRIPTS\Scripts Outlook\reglas-outlook.js",
            ),
            (
                "reglas-outlook-v2.js",
                r"11 SISTEMAS Y SCRIPTS\Scripts Outlook\reglas-outlook-v2.js",
            ),
            (
                "renombrar-carpetas-outlook.js",
                r"11 SISTEMAS Y SCRIPTS\Scripts Outlook\renombrar-carpetas-outlook.js",
            ),
            (
                "inventario-apps",
                r"11 SISTEMAS Y SCRIPTS\Inventario de aplicaciones",
            ),
            (
                "Control de Bateria",
                r"11 SISTEMAS Y SCRIPTS\Control de bateria",
            ),
            (
                "RESPALDO VPS",
                r"12 RESPALDOS Y COMPRIMIDOS\Respaldo VPS GI-NAOS 2026-06-04",
            ),
            (
                "respaldo-datos-20260918-1302",
                r"12 RESPALDOS Y COMPRIMIDOS\Respaldo equipo (datos y config) 2026-09-18",
            ),
            ("PAQUETES PU.zip", r"12 RESPALDOS Y COMPRIMIDOS\PAQUETES PU.zip"),
            ("IMPRESORA", r"13 INSTALADORES Y DRIVERS\Driver impresora x64"),
            ("ISO\u{00B4}s", r"13 INSTALADORES Y DRIVERS\ISO"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        let reglas_nombre = [
            (r"(?i)cotiz|complemento|confirmaci|proveedor|comparativo|\bEXT[_ -]", "COT"),
            (r"(?i)deflact", "DEF"),
            (r"(?i)sanci|^paquete", "SAN"),
            (r"(?i)reporte|^RD[ _-]|bit.cora", "REP"),
            (r"(?i)^OT[ _-]?\d|orden(es)? de trabajo|contrato|dossier", "OT"),
            (r"(?i)^PTE", "PTE"),
            (r"(?i)generador", "GEN"),
            (r"(?i)vi.tico", "VIA"),
            (r"(?i)identidad|reuni|minuta", "INS"),
            (r"(?i)respaldo|backup", "RES"),
            (r"(?i)^ISO|driver|instalador|setup", "INST"),
        ]
        .into_iter()
        .map(|(patron, categoria)| ReglaRegex {
            patron: patron.to_string(),
            categoria: categoria.to_string(),
        })
        .collect();

        let reglas_ext: HashMap<String, String> = [
            (".js", "SIS"),
            (".ps1", "SIS"),
            (".py", "SIS"),
            (".cmd", "SIS"),
            (".bat", "SIS"),
            (".md", "SIS"),
            (".sql", "RES"),
            (".zip", "RES"),
            (".rar", "RES"),
            (".7z", "RES"),
            (".gz", "RES"),
            (".tar", "RES"),
            (".iso", "INST"),
            (".exe", "INST"),
            (".msi", "INST"),
        ]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v.to_string()))
        .collect();

        Self {
            no_tocar,
            categorias,
            plan_fijo,
            reglas_nombre,
            reglas_ext,
        }
    }
}

pub fn config_path_default() -> PathBuf {
    let local = std::env::var_os("LOCALAPPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    local.join("OrdenadorArchivos").join("config.json")
}

pub fn validar_config_descargas(cfg: &ConfigDescargas) -> Result<(), String> {
    for exc in &cfg.excluidas {
        if exc.contains('\\') || exc.contains('/') {
            return Err(format!(
                "Carpeta excluida inválida en descargas.excluidas (solo nombre de carpeta): '{}'",
                exc
            ));
        }
        validar_relativa_segura(exc, "descargas.excluidas")?;
    }
    Ok(())
}

pub fn validar_config_documentos(cfg: &ConfigDocumentos) -> Result<(), String> {
    for (cod, dir) in &cfg.categorias {
        validar_relativa_segura(dir, &format!("documentos.categorias['{}']", cod))?;
    }

    for (nombre, rel) in &cfg.plan_fijo {
        validar_relativa_segura(rel, &format!("documentos.plan_fijo['{}']", nombre))?;
    }

    for (idx, regla) in cfg.reglas_nombre.iter().enumerate() {
        Regex::new(&regla.patron).map_err(|e| {
            format!(
                "Regex inválida en documentos.reglas_nombre[{}] ('{}', categoría '{}'): {}",
                idx, regla.patron, regla.categoria, e
            )
        })?;
        if !cfg.categorias.contains_key(&regla.categoria) {
            return Err(format!(
                "Categoría desconocida '{}' en documentos.reglas_nombre[{}] ('{}')",
                regla.categoria, idx, regla.patron
            ));
        }
    }

    for (ext, cod) in &cfg.reglas_ext {
        if !cfg.categorias.contains_key(cod) {
            return Err(format!(
                "Categoría desconocida '{}' en documentos.reglas_ext['{}']",
                cod, ext
            ));
        }
    }

    Ok(())
}

pub fn validar_config(cfg: &AppConfig) -> Result<(), String> {
    validar_config_descargas(&cfg.descargas)?;
    validar_config_documentos(&cfg.documentos)
}

/// Carga la configuración desde `path` si existe, validándola; si está corrupta o es inválida retorna error visible.
pub fn cargar_config_si_existe(path: Option<&Path>) -> Result<AppConfig, String> {
    let p = path.map(PathBuf::from).unwrap_or_else(config_path_default);
    if !sys::ruta_larga(&p).exists() {
        return Ok(AppConfig::default());
    }
    cargar_config_estricto(&p)
}

pub fn cargar_config_estricto(path: &Path) -> Result<AppConfig, String> {
    let raw = fs::read_to_string(sys::ruta_larga(path))
        .map_err(|e| format!("No se pudo leer configuración '{}': {}", path.display(), e))?;
    let clean = raw.trim_start_matches('\u{feff}');
    let cfg = serde_json::from_str::<AppConfig>(clean)
        .map_err(|e| format!("JSON inválido en '{}': {}", path.display(), e))?;
    validar_config(&cfg).map_err(|e| format!("Configuración inválida en '{}': {}", path.display(), e))?;
    Ok(cfg)
}

/// Guarda `config.json` de forma atómica (temporal + flush/sync + reemplazo) preservando el anterior si falla.
pub fn guardar_config(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    validar_config(cfg)?;
    let padre = path
        .parent()
        .ok_or_else(|| format!("Ruta de configuración sin carpeta padre: {}", path.display()))?;
    fs::create_dir_all(sys::ruta_larga(padre))
        .map_err(|e| format!("No se pudo crear carpeta de configuración: {}", e))?;

    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Error serializando config.json: {}", e))?;

    let pid = std::process::id();
    let mut tmp_opt: Option<(PathBuf, fs::File)> = None;
    for _ in 0..100 {
        let seq = CFG_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let cand = padre.join(format!(".config_tmp_{}_{}.json", pid, seq));
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(sys::ruta_larga(&cand))
        {
            Ok(f) => {
                tmp_opt = Some((cand, f));
                break;
            }
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("No se pudo crear temporal de config: {}", e)),
        }
    }
    let (tmp_path, mut tmp_file) =
        tmp_opt.ok_or_else(|| "Sin nombre temporal libre para config.json".to_string())?;

    let write_res = tmp_file
        .write_all(json.as_bytes())
        .and_then(|_| tmp_file.flush())
        .and_then(|_| tmp_file.sync_all());
    drop(tmp_file);

    if let Err(e) = write_res {
        let _ = fs::remove_file(sys::ruta_larga(&tmp_path));
        return Err(format!("Error escribiendo temporal de config.json: {}", e));
    }

    if let Err(e) = sys::reemplazar_atomico(&tmp_path, path) {
        let _ = fs::remove_file(sys::ruta_larga(&tmp_path));
        return Err(format!("Error reemplazando config.json: {}", e));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_config_roundtrip() {
        let dir = std::env::temp_dir().join(format!("ord_test_cfg_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let cfg_path = dir.join("config.json");

        let mut cfg = AppConfig::default();
        cfg.documentos.no_tocar.push("MiCarpetaPrivada".into());
        guardar_config(&cfg_path, &cfg).unwrap();

        let loaded = cargar_config_estricto(&cfg_path).unwrap();
        assert!(loaded.documentos.no_tocar.contains(&"MiCarpetaPrivada".to_string()));
        assert_eq!(loaded.descargas.limite_duplicados_mb, 60);

        // Migración desde nombre antiguo `dias_basura_minutos`
        let old_json = serde_json::json!({
            "descargas": {
                "excluidas": [],
                "ext_doc": [],
                "ext_soft": [],
                "ext_iso": [],
                "ext_zip": [],
                "ext_media": [],
                "ext_code": [],
                "limite_duplicados_mb": 60,
                "dias_basura_minutos": 25
            },
            "documentos": ConfigDocumentos::default()
        });
        fs::write(&cfg_path, old_json.to_string()).unwrap();
        let migrated = cargar_config_estricto(&cfg_path).unwrap();
        assert_eq!(migrated.descargas.antiguedad_basura_minutos, 25);

        // Rechaza rutas con .. o absolutas, y regex inválidas
        let mut cfg_bad_rel = AppConfig::default();
        cfg_bad_rel
            .documentos
            .plan_fijo
            .insert("mal".into(), r"..\afuera".into());
        assert!(validar_config(&cfg_bad_rel).is_err());

        let mut cfg_bad_abs = AppConfig::default();
        cfg_bad_abs
            .documentos
            .categorias
            .insert("BAD".into(), r"C:\Windows\Temp".into());
        assert!(validar_config(&cfg_bad_abs).is_err());

        let mut cfg_bad_re = AppConfig::default();
        cfg_bad_re.documentos.reglas_nombre.push(ReglaRegex {
            patron: "[sin_cerrar".into(),
            categoria: "COT".into(),
        });
        assert!(validar_config(&cfg_bad_re).is_err());

        // Config corrupta produce error visible en cargar_config_si_existe
        fs::write(&cfg_path, "{json roto").unwrap();
        assert!(cargar_config_si_existe(Some(&cfg_path)).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
