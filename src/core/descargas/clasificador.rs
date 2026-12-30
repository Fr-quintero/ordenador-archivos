use crate::core::common::es_descarga_en_curso;
use crate::core::config::ConfigDescargas;
use crate::core::descargas::context::{
    contiene_ext, extension_lower, fecha_mod_ymd, get_arbol_archivos, regex_ymd, rel_path,
    Contexto,
};
use crate::core::descargas::{CATS, CAT_CODE, CAT_DOC, CAT_MEDIA, CAT_SOFT, CAT_ZIP, REV_DIR};
use crate::sys;
use chrono::Local;
use regex::Regex;
use std::fs;
use std::sync::OnceLock;
use std::time::SystemTime;

pub(super) fn limpiar_basura_y_vacios(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    static RE_BASURA: OnceLock<Regex> = OnceLock::new();
    let re_basura = RE_BASURA.get_or_init(|| {
        Regex::new(r"(?i)^(?:~\$.*|\._.*|\.DS_Store|Thumbs\.db|desktop\.ini)$").unwrap()
    });

    (ctx.on_log)("[1/7] Enviando basura a cuarentena y aislando archivos 0 bytes...");
    let ahora = SystemTime::now();
    let min_basura_secs = cfg.antiguedad_basura_minutos.saturating_mul(60);
    let fecha_hoy = Local::now().format("%Y-%m-%d").to_string();
    let dir_cuarentena = ctx.root.join(".ordenador").join("cuarentena").join(fecha_hoy);
    let mut vacios = Vec::new();
    for f in get_arbol_archivos(ctx.root, &cfg.excluidas) {
        if ctx.error_fatal.is_some() {
            return;
        }
        let rel = rel_path(ctx.root, &f.path);
        if es_descarga_en_curso(&f.name) {
            ctx.anota("omitido_descarga_en_curso", &rel, "", "");
            continue;
        }
        if re_basura.is_match(&f.name) {
            if !rel.contains('\\') && f.name.eq_ignore_ascii_case("desktop.ini") {
                continue;
            }
            let Some(m) = f.modified else {
                ctx.anota("omitido_basura_sin_fecha", &rel, "", "fecha ilegible");
                continue;
            };
            match ahora.duration_since(m) {
                Ok(elapsed) => {
                    if elapsed.as_secs() < min_basura_secs {
                        ctx.anota("omitido_basura_reciente", &rel, "", "archivo reciente");
                        continue;
                    }
                }
                Err(_) => {
                    ctx.anota("omitido_basura_fecha_futura", &rel, "", "fecha futura");
                    continue;
                }
            }
            if !ctx.simular {
                sys::quitar_solo_lectura(&f.path);
            }
            ctx.trae_a_carpeta(
                &f.path,
                &dir_cuarentena,
                "cuarentena_basura",
                &format!("{} B", f.length),
            );
        } else if f.length == 0 {
            let ext = extension_lower(&f.path);
            if ext != ".lock" && !ext.is_empty() {
                vacios.push(f.path);
            }
        }
    }

    let dir_vacios = ctx.root.join(REV_DIR).join("vacios_0B");
    for vp in vacios {
        if ctx.error_fatal.is_some() {
            return;
        }
        if sys::ruta_larga(&vp).exists() {
            ctx.trae_a_carpeta(&vp, &dir_vacios, "cuarentena_vacio", "");
        }
    }
}

pub(super) fn clasificar_raiz(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    if ctx.error_fatal.is_some() {
        return;
    }
    (ctx.on_log)("[2/7] Clasificando archivos sueltos de la raíz...");
    let Ok(entries) = fs::read_dir(sys::ruta_larga(ctx.root)) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    let re_ymd = regex_ymd();

    for ent in items {
        if ctx.error_fatal.is_some() {
            return;
        }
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
            Some(ctx.root.join(CAT_SOFT).join("Imagenes_ISO"))
        } else if contiene_ext(&cfg.ext_soft, &ext) {
            Some(ctx.root.join(CAT_SOFT))
        } else if contiene_ext(&cfg.ext_zip, &ext) {
            Some(ctx.root.join(CAT_ZIP))
        } else if contiene_ext(&cfg.ext_media, &ext) {
            Some(ctx.root.join(CAT_MEDIA))
        } else if contiene_ext(&cfg.ext_code, &ext) {
            Some(ctx.root.join(CAT_CODE))
        } else if contiene_ext(&cfg.ext_doc, &ext) {
            Some(ctx.root.join(CAT_DOC))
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

pub(super) fn clasificar_carpetas_raiz(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    if ctx.error_fatal.is_some() {
        return;
    }
    (ctx.on_log)("[3/7] Clasificando carpetas sueltas de la raíz...");
    let Ok(entries) = fs::read_dir(sys::ruta_larga(ctx.root)) else {
        return;
    };
    let mut items: Vec<_> = entries.flatten().collect();
    items.sort_by_key(|e| e.file_name());
    for ent in items {
        if ctx.error_fatal.is_some() {
            return;
        }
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
        ctx.trae_a_carpeta(&path, &ctx.root.join(CAT_DOC), "clasificar_carpeta", "");
    }
}

pub(super) fn reubicar_en_documentos(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    if ctx.error_fatal.is_some() {
        return;
    }
    (ctx.on_log)("[4/7] Reubicando ISO y comprimidos dentro de 01_Documentos...");
    let doc_root = ctx.root.join(CAT_DOC);
    if !sys::ruta_larga(&doc_root).exists() {
        return;
    }
    let Ok(entries) = fs::read_dir(sys::ruta_larga(&doc_root)) else {
        return;
    };
    for ent in entries.flatten() {
        if ctx.error_fatal.is_some() {
            return;
        }
        let path = sys::sin_prefijo(&ent.path());
        let Ok(meta) = ent.metadata() else { continue };
        let name = ent.file_name().to_string_lossy().to_string();
        if meta.is_dir() {
            if name.eq_ignore_ascii_case("ventoy-1.1.17-windows") {
                ctx.trae_a_carpeta(&path, &ctx.root.join(CAT_SOFT), "reubicar", "");
            } else if ["ISO", "7Z", "RAR", "ZIP"]
                .iter()
                .any(|s| s.eq_ignore_ascii_case(&name))
            {
                let sub = if name.eq_ignore_ascii_case("ISO") {
                    ctx.root.join(CAT_SOFT).join("Imagenes_ISO")
                } else {
                    ctx.root.join(CAT_ZIP).join(&name)
                };
                ctx.trae_a_carpeta(&path, &sub, "reubicar", "");
            }
        } else {
            let ext = extension_lower(&path);
            if contiene_ext(&cfg.ext_iso, &ext) {
                ctx.trae_a_carpeta(
                    &path,
                    &ctx.root.join(CAT_SOFT).join("Imagenes_ISO"),
                    "clasificar",
                    "",
                );
            } else if contiene_ext(&cfg.ext_zip, &ext) {
                ctx.trae_a_carpeta(&path, &ctx.root.join(CAT_ZIP), "clasificar", "");
            }
        }
    }
}

pub(super) fn ordenar_interior_documentos(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    if ctx.error_fatal.is_some() {
        return;
    }
    static RE_CAT_NUM: OnceLock<Regex> = OnceLock::new();
    static RE_COT: OnceLock<Regex> = OnceLock::new();
    static RE_ORD: OnceLock<Regex> = OnceLock::new();
    static RE_REP: OnceLock<Regex> = OnceLock::new();
    static RE_PER: OnceLock<Regex> = OnceLock::new();

    let re_cat_num = RE_CAT_NUM.get_or_init(|| Regex::new(r"^0[1-9]_").unwrap());
    let re_cot = RE_COT.get_or_init(|| {
        Regex::new(r"(?i)cotizac|complemento|confirmaci|proveedor|oferta|comparativ").unwrap()
    });
    let re_ord = RE_ORD.get_or_init(|| {
        Regex::new(r"(?i)^OT[ _\-]|^OT\d|\bPAQUETE\b|^REV_|contrato|dossier|obra en proceso|orden(es)? de trabajo|claves|p\.?u\.?$").unwrap()
    });
    let re_rep = RE_REP.get_or_init(|| {
        Regex::new(r"(?i)^RD|reporte|pue|dashboard|bitacora|^PE$|^PU$|analisis|retroactiv|actividades").unwrap()
    });
    let re_per = RE_PER.get_or_init(|| {
        Regex::new(r"(?i)^(aurelio|lorenzo|miguel|emilio|frank|mariana|jose|luis|juan|carlos|daniel|sergio|ricardo|alberto|gerardo)\b").unwrap()
    });

    (ctx.on_log)("[5/7] Ordenando el interior de 01_Documentos...");
    let doc_root = ctx.root.join(CAT_DOC);
    if !sys::ruta_larga(&doc_root).exists() {
        return;
    }

    let mut tematicas = Vec::new();
    if let Ok(entries) = fs::read_dir(sys::ruta_larga(&doc_root)) {
        for ent in entries.flatten() {
            if ctx.error_fatal.is_some() {
                return;
            }
            if ent.metadata().map(|m| m.is_dir()).unwrap_or(false) {
                let name = ent.file_name().to_string_lossy().to_string();
                if re_cat_num.is_match(&name) {
                    tematicas.push(name);
                }
            }
        }
    }
    tematicas.sort();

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
            if ctx.error_fatal.is_some() {
                return;
            }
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
                    let rel = rel_path(ctx.root, &path);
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
                        &ctx.root.join(CAT_SOFT).join("Imagenes_ISO"),
                        "ordenar_documentos",
                        "",
                    );
                    continue;
                }
                if contiene_ext(&cfg.ext_zip, &ext) {
                    ctx.trae_a_carpeta(&path, &ctx.root.join(CAT_ZIP), "ordenar_documentos", "");
                    continue;
                }
                if contiene_ext(&cfg.ext_soft, &ext) {
                    ctx.trae_a_carpeta(&path, &ctx.root.join(CAT_SOFT), "ordenar_documentos", "");
                    continue;
                }
                let bdir = doc_root.join(bucket_de(&ext));
                if !ctx.simular && !sys::ruta_larga(&bdir).exists() {
                    let _ = fs::create_dir_all(sys::ruta_larga(&bdir));
                }
                ctx.trae_a_carpeta(&path, &bdir, "ordenar_documentos", "");
            }
        }
    }
}
