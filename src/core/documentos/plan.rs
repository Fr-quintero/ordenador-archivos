use crate::core::common::es_descarga_en_curso;
use crate::core::config::ConfigDocumentos;
use crate::sys;
use regex::Regex;
use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

pub(super) struct ItemPlan {
    pub origen: PathBuf,
    pub destino: PathBuf,
    pub motivo: String,
}

pub(super) fn calcular_plan(root: &Path, cfg: &ConfigDocumentos) -> (Vec<ItemPlan>, Vec<String>) {
    let mut plan = Vec::new();
    let mut sin_clasificar = Vec::new();

    let plan_fijo: HashMap<String, String> = cfg
        .plan_fijo
        .iter()
        .map(|(k, v)| (k.to_lowercase(), v.clone()))
        .collect();
    let reglas_nombre: Vec<(Regex, &str)> = cfg
        .reglas_nombre
        .iter()
        .filter_map(|r| Regex::new(&r.patron).ok().map(|re| (re, r.categoria.as_str())))
        .collect();
    let todas_categorias: Vec<&str> = cfg.categorias.values().map(String::as_str).collect();

    let Ok(entries) = fs::read_dir(sys::ruta_larga(root)) else {
        return (plan, sin_clasificar);
    };

    for ent in entries.flatten() {
        let full = sys::sin_prefijo(&ent.path());
        let name = ent.file_name().to_string_lossy().to_string();
        let lower = name.to_lowercase();

        if cfg.no_tocar.iter().any(|n| n.eq_ignore_ascii_case(&name))
            || todas_categorias.iter().any(|c| c.eq_ignore_ascii_case(&name))
            || name.starts_with('_')
            || lower.starts_with("00 - ")
            || name.starts_with('.')
            || sys::es_reparse_point(&full)
            || name.starts_with("~$")
        {
            continue;
        }
        let is_dir = ent.metadata().map(|m| m.is_dir()).unwrap_or(false);
        if !is_dir && es_descarga_en_curso(&name) {
            continue;
        }

        let mut dest_rel: Option<String> = None;
        let mut motivo = String::new();

        if let Some(d) = plan_fijo.get(&lower) {
            dest_rel = Some(d.clone());
            motivo = "plan".into();
        } else {
            for (re, cod) in &reglas_nombre {
                if re.is_match(&name) {
                    if let Some(cat_dir) = cfg.categorias.get(*cod) {
                        dest_rel = Some(format!(r"{}\{}", cat_dir, name));
                        motivo = format!("nombre:{}", cod);
                        break;
                    }
                }
            }
            if dest_rel.is_none() && !is_dir {
                let mut ext = full
                    .extension()
                    .and_then(|e| e.to_str())
                    .map(|e| format!(".{}", e.to_ascii_lowercase()))
                    .unwrap_or_default();
                if lower.ends_with(".tar.gz") {
                    ext = ".gz".into();
                }
                if let Some(cod) = cfg.reglas_ext.get(&ext) {
                    if let Some(cat_dir) = cfg.categorias.get(cod) {
                        dest_rel = Some(format!(r"{}\{}", cat_dir, name));
                        motivo = format!("ext:{}", ext);
                    }
                }
            }
        }

        if let Some(rel) = dest_rel {
            plan.push(ItemPlan {
                origen: full,
                destino: root.join(rel),
                motivo,
            });
        } else {
            sin_clasificar.push(name);
        }
    }

    let raices_cat: Vec<PathBuf> = todas_categorias.iter().map(|c| root.join(c)).collect();
    plan.sort_by(|a, b| {
        let a_top = if raices_cat.iter().any(|r| r == &a.destino) { 0 } else { 1 };
        let b_top = if raices_cat.iter().any(|r| r == &b.destino) { 0 } else { 1 };
        a_top.cmp(&b_top).then_with(|| a.destino.cmp(&b.destino))
    });
    sin_clasificar.sort();

    (plan, sin_clasificar)
}
