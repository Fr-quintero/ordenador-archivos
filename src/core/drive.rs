use crate::sys;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

#[derive(Debug, Clone)]
pub enum EstadoDrive {
    Cerrado,
    Abierto(PathBuf),
    AbiertoSinRuta,
}

/// Detecta si `GoogleDriveFS.exe` está abierto y devuelve la ruta del ejecutable si se conoce.
pub fn detectar_estado_drive() -> EstadoDrive {
    let script = r#"
$p = Get-Process -Name GoogleDriveFS -ErrorAction SilentlyContinue
if (-not $p) { exit 0 }
$exe = ($p | Where-Object { $_.Path } | Select-Object -First 1).Path
if (-not $exe) {
    foreach ($base in @('C:\Program Files\Google\Drive File Stream', 'C:\Program Files (x86)\Google\Drive File Stream', "$env:LOCALAPPDATA\Google\DriveFS")) {
        if (Test-Path $base) {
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
        EstadoDrive::Abierto(PathBuf::from(out))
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

    pub fn suspender_si_activo(
        habilitado: bool,
        log: &dyn Fn(&str),
    ) -> Result<Self, String> {
        if !habilitado {
            return Ok(Self::none());
        }
        let exe = match detectar_estado_drive() {
            EstadoDrive::Cerrado => return Ok(Self::none()),
            EstadoDrive::Abierto(p) if p.exists() => p,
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
            if !esta_abierto() && Path::new(exe).exists() {
                let _ = Command::new(exe).spawn();
            }
        }
    }
}
