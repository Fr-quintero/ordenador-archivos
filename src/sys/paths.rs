use std::fs::OpenOptions;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;

const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;

/// Expande variables de entorno estilo `%USERPROFILE%` en Windows.
pub fn expand_env_vars(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        if let Some(end) = after.find('%') {
            let var = &after[..end];
            if let Ok(val) = std::env::var(var) {
                out.push_str(&val);
            } else {
                out.push('%');
                out.push_str(var);
                out.push('%');
            }
            rest = &after[end + 1..];
        } else {
            out.push_str(&rest[start..]);
            rest = "";
            break;
        }
    }
    out.push_str(rest);
    out
}

/// Resuelve la carpeta real de Descargas del usuario (Shell Folders o fallback).
pub fn carpeta_descargas() -> PathBuf {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders",
        ) {
            if let Ok(val) = hkcu.get_value::<String, _>("{374DE290-123F-4565-9164-39C4925E467B}") {
                let expanded = expand_env_vars(&val);
                let p = PathBuf::from(expanded.trim_end_matches('\\'));
                if p.exists() {
                    return p;
                }
            }
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\Default"));
    home.join("Downloads")
}

/// Resuelve la carpeta real de Documentos del usuario (Shell Folders o fallback).
pub fn carpeta_documentos() -> PathBuf {
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_CURRENT_USER;
        use winreg::RegKey;
        if let Ok(hkcu) = RegKey::predef(HKEY_CURRENT_USER).open_subkey(
            "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\User Shell Folders",
        ) {
            if let Ok(val) = hkcu.get_value::<String, _>("Personal") {
                let expanded = expand_env_vars(&val);
                let p = PathBuf::from(expanded.trim_end_matches('\\'));
                if p.exists() {
                    return p;
                }
            }
        }
    }
    let home = std::env::var_os("USERPROFILE")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("C:\\Users\\Default"));
    home.join("Documents")
}

/// Agrega el prefijo extendido `\\?\` cuando la ruta supera 240 unidades UTF-16.
/// Resuelve rutas relativas antes de prefijar porque `\\?\` exige rutas absolutas en Windows.
pub fn ruta_larga(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() || p.to_string_lossy().starts_with(r"\\?\") {
        p.to_path_buf()
    } else {
        std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf())
    };
    let s = abs.to_string_lossy();
    if s.starts_with(r"\\?\") {
        return abs;
    }
    if s.encode_utf16().count() > 240 {
        if let Some(unc) = s.strip_prefix(r"\\") {
            return PathBuf::from(format!(r"\\?\UNC\{}", unc));
        }
        return PathBuf::from(format!(r"\\?\{}", s));
    }
    abs
}

/// Elimina el prefijo `\\?\` o `\\?\UNC\` si está presente.
pub fn sin_prefijo(p: &Path) -> PathBuf {
    let s = p.to_string_lossy();
    if let Some(unc) = s.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{}", unc));
    }
    if let Some(rest) = s.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    p.to_path_buf()
}

/// Normaliza un `Path` quitando `\\?\` y barras finales.
pub fn normalizar_raiz(p: &Path) -> PathBuf {
    let clean = sin_prefijo(p);
    let s = clean.to_string_lossy();
    let trimmed = s.trim_end_matches(['\\', '/']);
    if trimmed.ends_with(':') {
        PathBuf::from(format!("{}\\", trimmed))
    } else {
        PathBuf::from(trimmed)
    }
}

/// Indica si una entrada es un reparse point (junction, symlink, etc.) en Windows.
pub fn es_reparse_point(path: &Path) -> bool {
    match std::fs::symlink_metadata(ruta_larga(path)) {
        Ok(meta) => (meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT) != 0,
        Err(_) => false,
    }
}

/// Quita el atributo de solo lectura antes de eliminar o mover si hace falta.
pub fn quitar_solo_lectura(path: &Path) {
    let lp = ruta_larga(path);
    if let Ok(meta) = std::fs::metadata(&lp) {
        let mut perms = meta.permissions();
        if perms.readonly() {
            // En Windows solo limpia FILE_ATTRIBUTE_READONLY (no aplica modo POSIX).
            #[allow(clippy::permissions_set_readonly_false)]
            perms.set_readonly(false);
            let _ = std::fs::set_permissions(&lp, perms);
        }
    }
}

/// Comprueba si un archivo está abierto/bloqueado por otro programa en Windows.
pub fn esta_en_uso(path: &Path) -> bool {
    let lp = ruta_larga(path);
    if let Ok(meta) = std::fs::metadata(&lp) {
        if meta.is_dir() {
            return false;
        }
    }
    match OpenOptions::new().read(true).share_mode(0).open(&lp) {
        Ok(_) => false,
        Err(e) => {
            matches!(e.raw_os_error(), Some(32) | Some(33))
                || e.kind() == std::io::ErrorKind::PermissionDenied
        }
    }
}

/// Devuelve la ruta del directorio de Windows usando `GetWindowsDirectoryW`.
pub fn carpeta_windows() -> PathBuf {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetWindowsDirectoryW(lpbuffer: *mut u16, usize: u32) -> u32;
        }
        use std::os::windows::ffi::OsStringExt;
        let mut buf = [0u16; 260];
        let len = unsafe { GetWindowsDirectoryW(buf.as_mut_ptr(), buf.len() as u32) };
        if len > 0 && (len as usize) < buf.len() {
            return PathBuf::from(std::ffi::OsString::from_wide(&buf[..len as usize]));
        }
        if len as usize >= buf.len() {
            let mut dyn_buf = vec![0u16; len as usize + 1];
            let len2 = unsafe { GetWindowsDirectoryW(dyn_buf.as_mut_ptr(), dyn_buf.len() as u32) };
            if len2 > 0 && (len2 as usize) < dyn_buf.len() {
                return PathBuf::from(std::ffi::OsString::from_wide(&dyn_buf[..len2 as usize]));
            }
        }
    }
    PathBuf::from(r"C:\Windows")
}

/// Abre una carpeta o archivo con el Explorador de Windows usando ruta absoluta del sistema.
pub fn abrir_en_explorador(path: &Path) -> std::io::Result<()> {
    Command::new(carpeta_windows().join("explorer.exe"))
        .arg(sin_prefijo(path))
        .spawn()
        .map(|_| ())
}

/// Renombra `src` a `dst` de forma atómica sin sobrescribir `dst` si ya existe (`MoveFileExW` con flags = 0).
pub fn rename_sin_sobrescribir(src: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;

    let src_l = ruta_larga(src);
    let dst_l = ruta_larga(dst);
    if dst_l.exists() {
        return Err(std::io::Error::new(
            std::io::ErrorKind::AlreadyExists,
            format!("El destino ya existe: {}", dst.display()),
        ));
    }
    let src_w: Vec<u16> = src_l
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = dst_l
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe { MoveFileExW(src_w.as_ptr(), dst_w.as_ptr(), 0) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

/// Reemplaza `dst` por `tmp` de forma atómica (`MOVEFILE_REPLACE_EXISTING`) para guardado seguro de config.
pub fn reemplazar_atomico(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::{MoveFileExW, MOVEFILE_REPLACE_EXISTING};

    let tmp_w: Vec<u16> = ruta_larga(tmp)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let dst_w: Vec<u16> = ruta_larga(dst)
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    let ok = unsafe { MoveFileExW(tmp_w.as_ptr(), dst_w.as_ptr(), MOVEFILE_REPLACE_EXISTING) };
    if ok != 0 {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_ruta_larga_y_sin_prefijo() {
        let rel = Path::new("carpeta_corta");
        let lr = ruta_larga(rel);
        assert!(lr.is_absolute());

        let larga = PathBuf::from(format!(r"C:\{}\archivo.txt", "a".repeat(250)));
        let pref = ruta_larga(&larga);
        assert!(pref.to_string_lossy().starts_with(r"\\?\"));
        assert_eq!(sin_prefijo(&pref), larga);
    }

    #[test]
    fn test_carpeta_windows_existe_y_tiene_system32() {
        let win = carpeta_windows();
        assert!(win.is_absolute());
        assert!(win.join("System32").is_dir());
    }
}
