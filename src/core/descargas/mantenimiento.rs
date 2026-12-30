use crate::core::common::{clave_ruta, es_descarga_en_curso};
use crate::core::config::ConfigDescargas;
use crate::core::descargas::context::{
    es_excluida_rel, extension_lower, fecha_mod_ymd, file_name_str, file_stem_str,
    get_arbol_archivos, md5_archivo, regex_numsuf, regex_ymd, rel_path, Contexto, FileEntry,
};
use crate::core::descargas::{CATS, DUP_DIR};
use crate::sys;
use regex::Regex;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

fn leer_hasta_llenar_o_eof(f: &mut File, buf: &mut [u8]) -> Result<usize, std::io::Error> {
    let mut total = 0;
    while total < buf.len() {
        let n = f.read(&mut buf[total..])?;
        if n == 0 {
            break;
        }
        total += n;
    }
    Ok(total)
}

/// Verifica que dos archivos tengan exactamente el mismo tamaño y los mismos bytes en streaming.
pub(super) fn archivos_identicos_por_contenido(a: &Path, b: &Path) -> Result<bool, String> {
    let mut fa = File::open(sys::ruta_larga(a)).map_err(|e| e.to_string())?;
    let mut fb = File::open(sys::ruta_larga(b)).map_err(|e| e.to_string())?;
    let ma = fa.metadata().map_err(|e| e.to_string())?;
    let mb = fb.metadata().map_err(|e| e.to_string())?;
    if ma.len() != mb.len() {
        return Ok(false);
    }
    let mut ba = vec![0u8; 64 * 1024];
    let mut bb = vec![0u8; 64 * 1024];
    loop {
        let na = leer_hasta_llenar_o_eof(&mut fa, &mut ba).map_err(|e| e.to_string())?;
        let nb = leer_hasta_llenar_o_eof(&mut fb, &mut bb).map_err(|e| e.to_string())?;
        if na != nb || ba[..na] != bb[..nb] {
            return Ok(false);
        }
        if na == 0 {
            return Ok(true);
        }
    }
}

pub(super) fn buscar_duplicados_md5(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    if ctx.error_fatal.is_some() {
        return;
    }
    static RE_DUP_SUF: OnceLock<Regex> = OnceLock::new();
    static RE_NORM_SEP: OnceLock<Regex> = OnceLock::new();
    let re_dup_suf =
        RE_DUP_SUF.get_or_init(|| Regex::new(r"(?i)(_\d+| - copia| - copy| copia)$").unwrap());
    let re_norm_sep = RE_NORM_SEP.get_or_init(|| Regex::new(r"[\s_\-\.]+").unwrap());
    let re_numsuf = regex_numsuf();

    (ctx.on_log)("[6/7] Buscando duplicados exactos en la misma carpeta...");
    let limite: u64 = cfg.limite_duplicados_mb.saturating_mul(1024 * 1024);
    let mut por_tam: HashMap<u64, Vec<FileEntry>> = HashMap::new();
    for f in get_arbol_archivos(ctx.root, &cfg.excluidas) {
        if ctx.desaparecidos.contains(&clave_ruta(&f.path)) || es_descarga_en_curso(&f.name) {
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
                let parent = f.path.parent().unwrap_or(ctx.root).to_path_buf();
                por_carpeta.entry(parent).or_default().push(f);
            }
            for (_, mut lista) in por_carpeta {
                if lista.len() < 2 {
                    continue;
                }
                lista.sort_by(|a, b| {
                    let a_suf = if re_numsuf.is_match(&file_stem_str(&a.path)) {
                        1
                    } else {
                        0
                    };
                    let b_suf = if re_numsuf.is_match(&file_stem_str(&b.path)) {
                        1
                    } else {
                        0
                    };
                    a_suf
                        .cmp(&b_suf)
                        .then_with(|| a.name.len().cmp(&b.name.len()))
                        .then_with(|| a.name.cmp(&b.name))
                });
                let keep_path = lista[0].path.clone();
                let keep_norm = normaliza(&file_stem_str(&keep_path));
                for m in lista.into_iter().skip(1) {
                    if ctx.error_fatal.is_some() {
                        return;
                    }
                    if normaliza(&file_stem_str(&m.path)) == keep_norm
                        && sys::ruta_larga(&m.path).exists()
                    {
                        match archivos_identicos_por_contenido(&keep_path, &m.path) {
                            Ok(true) => {
                                let rel = rel_path(ctx.root, &m.path);
                                let dst = ctx.root.join(DUP_DIR).join(&rel);
                                ctx.trae(&m.path, &dst, "duplicado_exacto", "");
                            }
                            Ok(false) => {
                                let rel = rel_path(ctx.root, &m.path);
                                ctx.anota(
                                    "ERROR_duplicado_diferente",
                                    &rel,
                                    "",
                                    "contenido distinto tras hash MD5, se conserva",
                                );
                                (ctx.on_log)(&format!(
                                    "AVISO: contenido distinto tras hash en {}, se conserva",
                                    m.path.display()
                                ));
                            }
                            Err(e) => {
                                let rel = rel_path(ctx.root, &m.path);
                                ctx.anota("ERROR_comparacion_duplicado", &rel, "", &e);
                                (ctx.on_log)(&format!(
                                    "Error comparando contenido de {} y {}: {}",
                                    keep_path.display(),
                                    m.path.display(),
                                    e
                                ));
                            }
                        }
                    }
                }
            }
        }
    }
}

pub(super) fn renombrar_genericos(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    if ctx.error_fatal.is_some() {
        return;
    }
    static RE_GENERICO: OnceLock<Regex> = OnceLock::new();
    static RE_CAT_TOP: OnceLock<Regex> = OnceLock::new();
    static RE_BAD_CHARS: OnceLock<Regex> = OnceLock::new();

    let re_generico = RE_GENERICO.get_or_init(|| {
        Regex::new(
            r"(?i)^(descarga|download|sin\s*t[ií]tulo|untitled|nuevo\s*documento|documento\s*\d*|imagen\s*\d*|image\s*\d*|scan(ned)?\s*\d*|archivo\s*\d*|file\s*\d*)$",
        )
        .unwrap()
    });
    let re_cat_top = RE_CAT_TOP.get_or_init(|| Regex::new(r"^0[1-5]_").unwrap());
    let re_bad_chars = RE_BAD_CHARS.get_or_init(|| Regex::new(r"[^\w\-\. ]+").unwrap());
    let re_numsuf = regex_numsuf();
    let re_ymd = regex_ymd();

    (ctx.on_log)("[7/7] Renombrando nombres genéricos y sufijos (N)...");
    for f in get_arbol_archivos(ctx.root, &cfg.excluidas) {
        if ctx.error_fatal.is_some() {
            return;
        }
        if ctx.desaparecidos.contains(&clave_ruta(&f.path))
            || es_descarga_en_curso(&f.name)
            || !sys::ruta_larga(&f.path).exists()
        {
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
        let padre = f.path.parent().unwrap_or(ctx.root);
        let es_generico = re_generico.is_match(&base) || re_generico.is_match(&limpio);
        let mut nuevo: Option<String> = None;

        if es_generico {
            if !re_ymd.is_match(&base) {
                let mut prefijo = String::new();
                let nombre_padre = file_name_str(padre);
                if padre != ctx.root && !re_cat_top.is_match(&nombre_padre) {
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
}

pub(super) fn podar_carpetas_vacias(ctx: &mut Contexto<'_>, cfg: &ConfigDescargas) {
    for _ in 0..5 {
        if ctx.error_fatal.is_some() {
            return;
        }
        let mut algo = false;
        let mut todas = Vec::new();
        let mut stack = vec![ctx.root.to_path_buf()];
        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(sys::ruta_larga(&dir)) else {
                continue;
            };
            for ent in entries.flatten() {
                let full = sys::sin_prefijo(&ent.path());
                let rel = rel_path(ctx.root, &full);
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
            if ctx.error_fatal.is_some() {
                return;
            }
            if ctx.desaparecidos.contains(&clave_ruta(&c)) {
                continue;
            }
            let leaf = file_name_str(&c);
            let es_raiz_cat = c.parent().is_some_and(|p| p == ctx.root)
                && CATS.iter().any(|ct| ct.eq_ignore_ascii_case(&leaf));
            if es_raiz_cat || !sys::ruta_larga(&c).exists() {
                continue;
            }
            let Ok(mut rd) = fs::read_dir(sys::ruta_larga(&c)) else {
                continue;
            };
            if rd.next().is_some() {
                continue;
            }
            let rel = rel_path(ctx.root, &c);
            if !ctx.simular {
                sys::quitar_solo_lectura(&c);
                if fs::remove_dir(sys::ruta_larga(&c)).is_err() {
                    continue;
                }
            }
            ctx.anota("podar_carpeta_vacia", &rel, "", "");
            if ctx.error_fatal.is_some() {
                return;
            }
            ctx.desaparecidos.insert(clave_ruta(&c));
            algo = true;
        }
        if !algo {
            break;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_archivos_identicos_por_contenido_detecta_diferencia_tardia() {
        let base = std::env::temp_dir().join(format!("ord_cmp_bytes_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(&base).unwrap();

        let p1 = base.join("a.bin");
        let p2 = base.join("b.bin");
        let p3 = base.join("c.bin");

        let mut datos_a = vec![b'X'; 150_000];
        let datos_b = datos_a.clone();
        fs::write(&p1, &datos_a).unwrap();
        fs::write(&p2, &datos_b).unwrap();
        assert!(archivos_identicos_por_contenido(&p1, &p2).unwrap());

        datos_a[140_000] = b'Y';
        fs::write(&p3, &datos_a).unwrap();
        assert!(!archivos_identicos_por_contenido(&p1, &p3).unwrap());

        let _ = fs::remove_dir_all(&base);
    }
}
