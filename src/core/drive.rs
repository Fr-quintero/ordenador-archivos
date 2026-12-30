use crate::sys;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum EstadoDrive {
    Cerrado,
    Abierto(PathBuf),
    AbiertoSinRuta,
    RutaNoConfiable(PathBuf),
}

/// Rutas de instalación confiables conocidas para `GoogleDriveFS.exe`.
pub fn rutas_base_drive_confiables() -> Vec<PathBuf> {
    let mut bases = Vec::new();
    let pf = std::env::var("ProgramFiles").unwrap_or_else(|_| r"C:\Program Files".into());
    bases.push(PathBuf::from(pf).join(r"Google\Drive File Stream"));
    let pf86 =
        std::env::var("ProgramFiles(x86)").unwrap_or_else(|_| r"C:\Program Files (x86)".into());
    bases.push(PathBuf::from(pf86).join(r"Google\Drive File Stream"));
    if let Ok(local) = std::env::var("LOCALAPPDATA") {
        if !local.is_empty() {
            bases.push(PathBuf::from(local).join(r"Google\DriveFS"));
        }
    }
    bases
}

/// Verifica que `exe` sea `GoogleDriveFS.exe`, no sea un reparse point y viva dentro de `bases_confiables`.
pub fn es_ruta_drive_confiable_en_bases(exe: &Path, bases_confiables: &[PathBuf]) -> bool {
    let Some(nombre) = exe.file_name().and_then(|s| s.to_str()) else {
        return false;
    };
    if !nombre.eq_ignore_ascii_case("GoogleDriveFS.exe") {
        return false;
    }
    if sys::es_reparse_point(exe) {
        return false;
    }
    let Ok(exe_canon) = fs::canonicalize(sys::ruta_larga(exe)) else {
        return false;
    };
    if !exe_canon.is_file() {
        return false;
    }
    bases_confiables.iter().any(|base| {
        if sys::es_reparse_point(base) {
            return false;
        }
        fs::canonicalize(sys::ruta_larga(base))
            .map(|base_canon| exe_canon.starts_with(&base_canon))
            .unwrap_or(false)
    })
}

/// Detecta si `GoogleDriveFS.exe` está abierto y valida que la ruta pertenezca a una ubicación confiable.
pub fn detectar_estado_drive() -> EstadoDrive {
    let script = r#"
$p = Get-Process -Name GoogleDriveFS -ErrorAction SilentlyContinue
if (-not $p) { exit 0 }
$exe = ($p | Where-Object { $_.Path } | Select-Object -First 1).Path
if (-not $exe) {
    foreach ($base in @("$env:ProgramFiles\Google\Drive File Stream", "${env:ProgramFiles(x86)}\Google\Drive File Stream", "$env:LOCALAPPDATA\Google\DriveFS")) {
        if ($base -and (Test-Path $base)) {
            $c = Get-ChildItem $base -Filter GoogleDriveFS.exe -Recurse -ErrorAction SilentlyContinue |
                 Sort-Object LastWriteTime -Descending | Select-Object -First 1
            if ($c) { $exe = $c.FullName; break }
        }
    }
}
if ($exe) { Write-Output $exe } else { Write-Output 'RUNNING' }
"#;
    let Ok(out) = sys::run_powershell_hidden(script) else {
        return EstadoDrive::Cerrado;
    };
    if out.is_empty() {
        EstadoDrive::Cerrado
    } else if out == "RUNNING" {
        EstadoDrive::AbiertoSinRuta
    } else {
        let path = PathBuf::from(out);
        if es_ruta_drive_confiable_en_bases(&path, &rutas_base_drive_confiables()) {
            EstadoDrive::Abierto(path)
        } else {
            EstadoDrive::RutaNoConfiable(path)
        }
    }
}

pub fn esta_abierto() -> bool {
    !matches!(detectar_estado_drive(), EstadoDrive::Cerrado)
}

/// Guardia RAII que cierra Google Drive al crearse (si se solicita) y lo reabre al destruirse.
pub struct DriveGuard {
    exe_reabrir: Option<PathBuf>,
}

impl DriveGuard {
    pub fn none() -> Self {
        Self { exe_reabrir: None }
    }

    pub fn suspender_si_activo(habilitado: bool, log: &dyn Fn(&str)) -> Result<Self, String> {
        if !habilitado {
            return Ok(Self::none());
        }
        let exe = match detectar_estado_drive() {
            EstadoDrive::Cerrado => return Ok(Self::none()),
            EstadoDrive::Abierto(p) if p.exists() => p,
            EstadoDrive::RutaNoConfiable(p) => {
                return Err(format!(
                    "Se detectó GoogleDriveFS.exe en una ruta no confiable o enlace simbólico ('{}'); por seguridad no se ejecutará. Ciérralo manualmente o marca 'Omitir Google Drive'.",
                    p.display()
                ));
            }
            EstadoDrive::Abierto(_) | EstadoDrive::AbiertoSinRuta => {
                return Err("Google Drive está abierto, pero no se encontró su ejecutable para poder reabrirlo automáticamente. Ciérralo manualmente o marca 'Omitir Google Drive'.".into());
            }
        };

        log("Cerrando Google Drive temporalmente para evitar resubidas...");
        let _ = Command::new(&exe).arg("--quit").spawn();

        for _ in 0..35 {
            if !esta_abierto() {
                log("Google Drive cerrado correctamente.");
                return Ok(Self {
                    exe_reabrir: Some(exe),
                });
            }
            std::thread::sleep(Duration::from_secs(1));
        }

        Err("Google Drive no se cerró en 35 s (podría estar sincronizando). Ciérralo manualmente desde la bandeja del sistema o marca 'Omitir Google Drive'.".into())
    }
}

impl Drop for DriveGuard {
    fn drop(&mut self) {
        if let Some(ref exe) = self.exe_reabrir {
            if !esta_abierto()
                && Path::new(exe).exists()
                && !sys::es_reparse_point(exe)
                && es_ruta_drive_confiable_en_bases(exe, &rutas_base_drive_confiables())
            {
                let _ = Command::new(exe).spawn();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_es_ruta_drive_confiable_en_bases() {
        let base = std::env::temp_dir().join(format!("ord_drive_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let trusted_sub = base.join("trusted").join("100.0");
        let untrusted_sub = base.join("evil");
        fs::create_dir_all(&trusted_sub).unwrap();
        fs::create_dir_all(&untrusted_sub).unwrap();

        let good = trusted_sub.join("GoogleDriveFS.exe");
        let wrong_name = trusted_sub.join("otro.exe");
        let evil = untrusted_sub.join("GoogleDriveFS.exe");
        fs::write(&good, b"MZ").unwrap();
        fs::write(&wrong_name, b"MZ").unwrap();
        fs::write(&evil, b"MZ").unwrap();

        let bases = vec![base.join("trusted")];
        assert!(es_ruta_drive_confiable_en_bases(&good, &bases));
        assert!(!es_ruta_drive_confiable_en_bases(&wrong_name, &bases));
        assert!(!es_ruta_drive_confiable_en_bases(&evil, &bases));

        let _ = fs::remove_dir_all(&base);
    }
}
