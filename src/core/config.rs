use crate::sys;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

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

/// Carga la configuración desde `path` si existe, o devuelve los valores por defecto.
pub fn cargar_config_o_default(path: Option<&Path>) -> AppConfig {
    let p = path.map(PathBuf::from).unwrap_or_else(config_path_default);
    let Ok(raw) = fs::read_to_string(sys::ruta_larga(&p)) else {
        return AppConfig::default();
    };
    let clean = raw.trim_start_matches('\u{feff}');
    serde_json::from_str::<AppConfig>(clean).unwrap_or_default()
}

pub fn cargar_config_estricto(path: &Path) -> Result<AppConfig, String> {
    let raw = fs::read_to_string(sys::ruta_larga(path))
        .map_err(|e| format!("No se pudo leer '{}': {}", path.display(), e))?;
    let clean = raw.trim_start_matches('\u{feff}');
    serde_json::from_str::<AppConfig>(clean)
        .map_err(|e| format!("JSON inválido en '{}': {}", path.display(), e))
}

pub fn guardar_config(path: &Path, cfg: &AppConfig) -> Result<(), String> {
    if let Some(padre) = path.parent() {
        fs::create_dir_all(sys::ruta_larga(padre))
            .map_err(|e| format!("No se pudo crear carpeta de configuración: {}", e))?;
    }
    let json = serde_json::to_string_pretty(cfg)
        .map_err(|e| format!("Error serializando config.json: {}", e))?;
    fs::write(sys::ruta_larga(path), json)
        .map_err(|e| format!("Error guardando config.json: {}", e))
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

        let _ = fs::remove_dir_all(&dir);
    }
}
